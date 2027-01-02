//! Persisted, explicitly authored 5.1 print graph. No guessed conversion
//! from a stereo project. Each strip is typed by its input and the graph
//! processes only FL FR FC LFE SL SR once converted at the ingress.
use crate::model::{Asset, Clip, Project, Source, TimeMode, Track};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const MASTER: &str = "master";
pub const MAX_BUSES: usize = 16;
pub const MAX_KEYS: usize = 4096;
/// A bounded room or speaker impulse response, on the native 48 kHz lattice.
pub const MAX_IR_FRAMES: usize = 8 * 48000;
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Speaker {
    FL,
    FR,
    FC,
    LFE,
    SL,
    SR,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    #[serde(rename = "native_5_1")]
    Native5_1,
    StereoMix,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lfe: Option<f64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GainKey {
    pub sample: u64,
    pub db: f64,
}
/// Piecewise-linear interpolation in dB on the absolute 48 kHz sample clock.
/// Before the first key hold its value; after the last key hold its value.
/// With no keys, use the base. No chunk-relative key seek or ramp reset.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Gain {
    pub db: f64,
    pub keys: Vec<GainKey>,
}
impl Gain {
    pub fn validate(&self) -> Result<(), String> {
        validate_db(self.db)?;
        if self.keys.len() > MAX_KEYS {
            return Err("too many gain automation keys".into());
        }
        let mut prev = None;
        for k in &self.keys {
            validate_db(k.db)?;
            if prev.is_some_and(|s| s >= k.sample) || k.sample > 48000 * 86400 * 30 {
                return Err(
                    "gain keys need strictly increasing absolute samples within 30 days".into(),
                );
            }
            prev = Some(k.sample);
        }
        Ok(())
    }
    pub fn at_db(&self, sample: u64) -> f64 {
        let n = self.keys.partition_point(|k| k.sample <= sample);
        if n == 0 {
            return self.keys.first().map_or(self.db, |k| k.db);
        }
        let a = &self.keys[n - 1];
        let Some(b) = self.keys.get(n) else {
            return a.db;
        };
        a.db + (b.db - a.db) * (sample - a.sample) as f64 / (b.sample - a.sample) as f64
    }
    pub fn at(&self, sample: u64) -> f64 {
        10f64.powf(self.at_db(sample) / 20.)
    }
    pub fn unity(&self) -> bool {
        self.db == 0. && self.keys.is_empty()
    }
}
fn validate_db(db: f64) -> Result<(), String> {
    if db.is_finite() && (-96.0..=24.).contains(&db) {
        Ok(())
    } else {
        Err("gain dB must be finite in -96..24".into())
    }
}
fn is_false(b: &bool) -> bool {
    !*b
}
fn master() -> String {
    MASTER.into()
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Send {
    pub bus: String,
    #[serde(default)]
    pub gain: Gain,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Insert {
    /// Odd symmetric linear-phase kernel in a named speaker or all six.
    /// Centering uses look-ahead and compensates its integer group delay.
    Fir {
        coeffs: Vec<f64>,
        #[serde(default)]
        speaker: Option<Speaker>,
    },
    Compressor(Compressor),
    NoiseRestore(NoiseRestore),
    Convolution(Convolution),
    WaveformRepair(WaveformRepair),
    SpectralRepair(SpectralRepair),
    Multiband(Multiband),
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Detector {
    #[default]
    Peak,
    Rms,
}
/// A linked, feed-forward dB-domain compressor. The key can be the input
/// of this insert, or a named processed submix. One gain scales all speakers.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Compressor {
    pub threshold_db: f64,
    pub ratio: f64,
    pub knee_db: f64,
    pub attack_ms: f64,
    pub release_ms: f64,
    pub lookahead_ms: f64,
    pub makeup_db: f64,
    pub detector: Detector,
    pub rms_ms: f64,
    pub detector_speakers: Vec<Speaker>,
    pub key_bus: Option<String>,
}
impl Default for Compressor {
    fn default() -> Self {
        Self {
            threshold_db: -18.,
            ratio: 4.,
            knee_db: 6.,
            attack_ms: 10.,
            release_ms: 100.,
            lookahead_ms: 0.,
            makeup_db: 0.,
            detector: Detector::Peak,
            rms_ms: 10.,
            detector_speakers: vec![
                Speaker::FL,
                Speaker::FR,
                Speaker::FC,
                Speaker::SL,
                Speaker::SR,
            ],
            key_bus: None,
        }
    }
}
impl Compressor {
    pub fn validate(&self) -> Result<(), String> {
        for (name, value, lo, hi) in [
            ("threshold_db", self.threshold_db, -96., 0.),
            ("ratio", self.ratio, 1., 40.),
            ("knee_db", self.knee_db, 0., 24.),
            ("attack_ms", self.attack_ms, 0., 2000.),
            ("release_ms", self.release_ms, 0., 10000.),
            ("lookahead_ms", self.lookahead_ms, 0., 100.),
            ("makeup_db", self.makeup_db, -24., 24.),
            ("rms_ms", self.rms_ms, 1., 1000.),
        ] {
            if !value.is_finite() || !(lo..=hi).contains(&value) {
                return Err(format!("compressor {name} must be finite in {lo}..{hi}"));
            }
        }
        let mut unique = BTreeSet::new();
        if self.detector_speakers.is_empty()
            || self.detector_speakers.len() > 6
            || self
                .detector_speakers
                .iter()
                .any(|s| !unique.insert(*s as usize))
        {
            return Err("compressor needs 1..6 unique detector_speakers".into());
        }
        Ok(())
    }
}
fn noise_fft() -> usize {
    2048
}
fn noise_strength() -> f64 {
    1.
}
fn noise_reduction() -> f64 {
    18.
}
fn noise_oversubtract() -> f64 {
    3.
}
fn noise_smoothing() -> f64 {
    25.
}
fn noise_speakers() -> Vec<Speaker> {
    vec![
        Speaker::FL,
        Speaker::FR,
        Speaker::FC,
        Speaker::SL,
        Speaker::SR,
    ]
}
fn read_clock_sample<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Sample {
        Number(u64),
        Decimal(String),
    }
    match Sample::deserialize(d)? {
        Sample::Number(n) => Ok(n),
        Sample::Decimal(s) => s.parse().map_err(serde::de::Error::custom),
    }
}
fn write_clock_sample<S: serde::Serializer>(v: &u64, s: S) -> Result<S::Ok, S::Error> {
    if *v > 100_000_000 {
        s.serialize_str(&v.to_string())
    } else {
        s.serialize_u64(*v)
    }
}
/// Explicit stationary noise print learned from a known noise-only interval
/// in this insert's own input, not automatic recognition or source separation.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoiseRestore {
    #[serde(
        deserialize_with = "read_clock_sample",
        serialize_with = "write_clock_sample"
    )]
    pub noise_start_sample: u64,
    #[serde(
        deserialize_with = "read_clock_sample",
        serialize_with = "write_clock_sample"
    )]
    pub noise_end_sample: u64,
    #[serde(default = "noise_fft")]
    pub fft_size: usize,
    #[serde(default = "noise_strength")]
    pub strength: f64,
    #[serde(default = "noise_reduction")]
    pub max_reduction_db: f64,
    #[serde(default = "noise_oversubtract")]
    pub oversubtract_db: f64,
    #[serde(default = "noise_smoothing")]
    pub smoothing_ms: f64,
    #[serde(default = "noise_speakers")]
    pub profile_speakers: Vec<Speaker>,
}
impl NoiseRestore {
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.fft_size, 512 | 1024 | 2048 | 4096 | 8192) {
            return Err("noise_restore fft_size must be 512,1024,2048,4096 or 8192".into());
        }
        let span = self
            .noise_end_sample
            .checked_sub(self.noise_start_sample)
            .unwrap_or(0);
        let min = (self.fft_size + 7 * (self.fft_size / 4)) as u64;
        if span < min || span > 48000 * 30 || self.noise_end_sample > 48000 * 86400 * 30 {
            return Err(format!("noise_restore needs an explicit noise-only interval of at least {min} samples (8 complete FFT windows), at most 30 seconds"));
        }
        for (name, v, lo, hi) in [
            ("strength", self.strength, 0., 1.),
            ("max_reduction_db", self.max_reduction_db, 0., 36.),
            ("oversubtract_db", self.oversubtract_db, -6., 12.),
            ("smoothing_ms", self.smoothing_ms, 0., 500.),
        ] {
            if !v.is_finite() || !(lo..=hi).contains(&v) {
                return Err(format!("noise_restore {name} must be finite in {lo}..{hi}"));
            }
        }
        let mut unique = BTreeSet::new();
        if self.profile_speakers.is_empty()
            || self.profile_speakers.len() > 6
            || self
                .profile_speakers
                .iter()
                .any(|p| !unique.insert(*p as usize))
        {
            return Err("noise_restore requires 1..6 unique profile_speakers".into());
        }
        Ok(())
    }
    pub fn bypass(&self) -> bool {
        self.strength == 0. || self.max_reduction_db == 0.
    }
}

/// Reviewed, nondestructive spectral attenuation brush. Coordinates are
/// the absolute 48 kHz record sample clock, never clip/source-relative or
/// automatically ripple-shifted. One real frequency gain is shared across
/// the explicitly linked speakers; independently selected channels outside
/// this list are not processed by the insert.
pub const MAX_SPECTRAL_WORK: u64 = 256 * 1024 * 1024;
pub const MAX_SPECTRAL_PROGRAM_FRAMES: u64 = 1800 * 48000;
pub const MAX_SPECTRAL_SOURCE_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_SPECTRAL_ASSET_BYTES: u64 = 256 * 1024 * 1024;
/// Exact direct source/record interval on the 48 kHz spectral profile.
/// Reject both genuine fractional edges and inconsistent endpoint sums
/// before any source decoding. J/L/managed clock expansion is not admitted.
pub(crate) fn spectral_clip_window(c:&Clip)->Result<(u64,u64,u64),String>{
    let exact=|seconds|crate::audio::native_pcm::samples(seconds,48000)
        .map_err(|e|format!("spectral repair requires exact 48k source and record sample lattice: {e}"));
    let record=exact(c.start)?;let source=exact(c.in_point)?;let count=exact(c.duration)?;
    if count==0||record.checked_add(count)!=Some(exact(c.start+c.duration)?)
        ||source.checked_add(count)!=Some(exact(c.in_point+c.duration)?){
        return Err("spectral repair requires nonempty consistent exact 48k half-open source and record edges".into());
    }
    Ok((record,source,count))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpectralKey {
    #[serde(deserialize_with = "read_clock_sample", serialize_with = "write_clock_sample")]
    pub sample: u64,
    pub low_hz: f64,
    pub high_hz: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpectralStroke {
    pub keys: Vec<SpectralKey>,
    pub time_feather_samples: u64,
    pub frequency_feather_hz: f64,
    pub attenuation_db: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpectralRepair {
    pub fft_size: usize,
    pub linked_speakers: Vec<Speaker>,
    pub strokes: Vec<SpectralStroke>,
}
impl SpectralRepair {
    fn work_upper(&self) -> Result<u64,String> {
        let hop=(self.fft_size/4) as u64;
        if hop==0 {return Err("spectral repair invalid hop".into());}
        let mut windows=0u64;
        for s in &self.strokes {
            if s.attenuation_db==0. {continue;}
            let first=s.keys.first().ok_or("spectral repair needs keys")?;
            let last=s.keys.last().ok_or("spectral repair needs keys")?;
            let span=last.sample.checked_sub(first.sample).and_then(|v|v.checked_add(s.time_feather_samples.checked_mul(2)?))
                .ok_or("spectral repair stroke extent overflow")?;
            windows=windows.checked_add(span/hop+2).ok_or("spectral repair window budget overflow")?;
        }
        if windows>32768{return Err("spectral repair active-window budget exceeded".into());}
        windows.checked_mul(self.fft_size as u64)
            .and_then(|v|v.checked_mul((self.linked_speakers.len()+self.strokes.len())as u64))
            .ok_or("spectral repair FFT/bin budget overflow".into())
    }
    pub fn validate(&self)->Result<(),String>{
        if !matches!(self.fft_size,1024|2048|4096|8192) || !(1..=32).contains(&self.strokes.len()){
            return Err("spectral repair requires fft_size 1024/2048/4096/8192 and 1..32 strokes".into());
        }
        let mut seen=BTreeSet::new();
        if self.linked_speakers.is_empty()||self.linked_speakers.len()>6||self.linked_speakers.iter().any(|sp|!seen.insert(*sp as usize)){
            return Err("spectral repair requires 1..6 unique linked speakers".into());
        }
        let hop=(self.fft_size/4)as u64;let bin=48000./self.fft_size as f64;
        for s in &self.strokes{
            if !(2..=64).contains(&s.keys.len()) || !(hop..=96000).contains(&s.time_feather_samples)
                || !(bin..=6000.).contains(&s.frequency_feather_hz)
                || !s.attenuation_db.is_finite() || (s.attenuation_db!=0.&&!(0.1..=60.).contains(&s.attenuation_db)) {
                return Err("spectral repair strokes need 2..64 keys, time feather >= hop up to 96000, frequency feather >= bin up to 6000, and attenuation 0 or .1..60 dB".into());
            }
            let mut prev=None;
            for k in &s.keys{
                if k.sample>48000*86400*30 || prev.is_some_and(|v|v>=k.sample)
                    || !(0.0..=24000.).contains(&k.low_hz) || !(0.0..=24000.).contains(&k.high_hz)
                    || k.high_hz-k.low_hz<bin {
                    return Err("spectral repair keys need strictly increasing absolute 48k sample positions and finite 0..24000 Hz core at least one FFT bin wide".into());
                }
                prev=Some(k.sample);
            }
            if s.keys.last().unwrap().sample-s.keys[0].sample<hop {
                return Err("spectral repair stroke core time must span at least one hop".into());
            }
        }
        if self.work_upper()?>MAX_SPECTRAL_WORK{return Err("spectral repair active FFT/bin work budget exceeded".into());}
        Ok(())
    }
    pub fn validate_span(&self,origin:u64,frames:u64)->Result<(),String>{
        self.validate()?;
        let end=origin.checked_add(frames).ok_or("spectral repair programme extent overflow")?;
        if frames==0||frames>MAX_SPECTRAL_PROGRAM_FRAMES||end>48000*86400*30{return Err("spectral repair full programme must be 1 sample..1800 seconds".into());}
        if self.strokes.iter().any(|s|s.keys[0].sample<origin||s.keys.last().unwrap().sample>end){
            return Err("spectral repair absolute record-clock stroke core extends beyond full programme".into());
        }
        Ok(())
    }
}
fn default_wet() -> f64 {
    1.
}
/// A pinned, causal room / speaker impulse response. Native mono applies the
/// same kernel independently to all six speakers; a declared 5.1(side) IR
/// supplies a separate diagonal kernel for each. No normalization or onset
/// guessing. The optional anchor is an explicit measured alignment offset.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Convolution {
    pub asset_id: String,
    pub sha256: String,
    #[serde(default = "default_wet")]
    pub wet: f64,
    #[serde(default)]
    pub wet_gain_db: f64,
    #[serde(default)]
    pub anchor_sample: usize,
}
impl Convolution {
    pub fn validate(&self) -> Result<(), String> {
        if self.asset_id.is_empty()
            || self.asset_id.len() > 80
            || self.sha256.len() != 64
            || !self
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("convolution requires an asset_id and pinned lowercase SHA256".into());
        }
        if !self.wet.is_finite()
            || !(0. ..=1.).contains(&self.wet)
            || !self.wet_gain_db.is_finite()
            || !(-96. ..=24.).contains(&self.wet_gain_db)
            || self.anchor_sample >= MAX_IR_FRAMES
        {
            return Err("convolution wet must be 0..1, wet_gain_db -96..24 and anchor_sample within 8 seconds".into());
        }
        Ok(())
    }
}
fn repair_context() -> usize {
    1024
}
fn repair_order() -> usize {
    24
}
fn repair_speakers() -> Vec<Speaker> {
    vec![
        Speaker::FL,
        Speaker::FR,
        Speaker::FC,
        Speaker::LFE,
        Speaker::SL,
        Speaker::SR,
    ]
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepairRegion {
    #[serde(
        deserialize_with = "read_clock_sample",
        serialize_with = "write_clock_sample"
    )]
    pub start_sample: u64,
    #[serde(
        deserialize_with = "read_clock_sample",
        serialize_with = "write_clock_sample"
    )]
    pub end_sample: u64,
}
/// Explicit manual damaged-sample intervals. No detector guesses whether a
/// transient is unwanted. Each gap has separate unmodified context before
/// and after, used for a two-sided linear-prediction bridge.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaveformRepair {
    pub regions: Vec<RepairRegion>,
    #[serde(default = "repair_context")]
    pub context_samples: usize,
    #[serde(default = "repair_order")]
    pub predictor_order: usize,
    #[serde(default = "repair_speakers")]
    pub speakers: Vec<Speaker>,
}
impl WaveformRepair {
    pub fn validate(&self) -> Result<(), String> {
        if !(128..=4096).contains(&self.context_samples)
            || !(2..=64).contains(&self.predictor_order)
            || self.predictor_order > self.context_samples / 4
        {
            return Err("waveform_repair requires context_samples 128..4096 and predictor_order 2..64 no more than context/4".into());
        }
        if self.regions.is_empty() || self.regions.len() > 64 {
            return Err("waveform_repair requires 1..64 explicit damaged intervals".into());
        }
        let mut selected = BTreeSet::new();
        if self.speakers.is_empty()
            || self.speakers.len() > 6
            || self.speakers.iter().any(|s| !selected.insert(*s as usize))
        {
            return Err("waveform_repair requires 1..6 unique selected speakers".into());
        }
        let context = self.context_samples as u64;
        let mut previous_context_end = 0u64;
        let mut total = 0u64;
        for r in &self.regions {
            let length = r.end_sample.checked_sub(r.start_sample).unwrap_or(0);
            if !(1..=512).contains(&length)
                || r.end_sample > 48000 * 86400 * 30 - context
                || r.start_sample < context
            {
                return Err("waveform_repair needs 1..512 sample half-open intervals with full surrounding context on the programme clock".into());
            }
            if r.start_sample - context < previous_context_end {
                return Err("waveform_repair regions and their clean contexts must be sorted and nonoverlapping".into());
            }
            previous_context_end = r.end_sample + context;
            total += length;
        }
        if total > 8192 {
            return Err(
                "waveform_repair supports at most 8192 total repaired samples per insert".into(),
            );
        }
        Ok(())
    }
}
fn multiband_taps() -> usize {
    4097
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Band {
    pub gain_db: f64,
    pub mute: bool,
    pub compressor: Option<Compressor>,
}
/// Complementary, centered linear-phase crossovers. Ordered bands from
/// low to high each have their own linked internal dynamics detector;
/// speakers excluded here are copied through exactly.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Multiband {
    pub crossovers_hz: Vec<f64>,
    #[serde(default = "multiband_taps")]
    pub taps: usize,
    pub bands: Vec<Band>,
    #[serde(default = "repair_speakers")]
    pub speakers: Vec<Speaker>,
}
impl Multiband {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=3).contains(&self.crossovers_hz.len())
            || self.bands.len() != self.crossovers_hz.len() + 1
        {
            return Err("multiband requires 1..3 ordered crossovers and exactly 2..4 bands".into());
        }
        if !matches!(self.taps, 257 | 513 | 1025 | 2049 | 4097 | 8193 | 16385) {
            return Err("multiband taps must be 257,513,1025,2049,4097,8193 or 16385".into());
        }
        // Conservative Blackman-Harris main-lobe width. Reject crossover
        // bands too close to resolve rather than inventing separation.
        let width = 8. * 48000. / (self.taps - 1) as f64;
        let mut previous = None;
        for &f in &self.crossovers_hz {
            if !f.is_finite()
                || f < 20.
                || f > 20000.
                || f < width / 2.
                || 24000. - f < width / 2.
                || previous.is_some_and(|p| f - p < width)
            {
                return Err(format!("multiband crossovers must be ascending 20..20000 Hz, separated by at least {width:.3} Hz for these taps and away from DC/Nyquist"));
            }
            previous = Some(f);
        }
        let mut selected = BTreeSet::new();
        if self.speakers.is_empty()
            || self.speakers.len() > 6
            || self.speakers.iter().any(|s| !selected.insert(*s as usize))
        {
            return Err("multiband requires 1..6 unique selected speakers".into());
        }
        for band in &self.bands {
            validate_db(band.gain_db)?;
            if let Some(c) = &band.compressor {
                c.validate()?;
                if c.key_bus.is_some() {
                    return Err("multiband compressor uses internal band detector only; no external key_bus".into());
                }
                if c.detector_speakers
                    .iter()
                    .any(|s| !selected.contains(&(*s as usize)))
                {
                    return Err(
                        "multiband detector speakers must be a subset of processed speakers".into(),
                    );
                }
            }
        }
        Ok(())
    }
    pub fn neutral(&self) -> bool {
        self.bands.iter().all(|b| {
            !b.mute
                && b.gain_db == 0.
                && b.compressor
                    .as_ref()
                    .is_none_or(|c| c.ratio == 1. && c.makeup_db == 0.)
        })
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Stage {
    pub gain: Gain,
    pub channel_gain_db: [f64; 6],
    pub mute: bool,
    pub inserts: Vec<Insert>,
}
impl Stage {
    pub fn key_buses(&self) -> impl Iterator<Item = &str> {
        self.inserts.iter().filter_map(|i| match i {
            Insert::Compressor(c) => c.key_bus.as_deref(),
            _ => None,
        })
    }
    pub fn has_multiband(&self) -> bool {
        self.inserts
            .iter()
            .any(|i| matches!(i, Insert::Multiband(_)))
    }
    pub fn has_spectral_repair(&self) -> bool { self.inserts.iter().any(|i|matches!(i,Insert::SpectralRepair(_))) }
    pub fn has_waveform_repair(&self) -> bool {
        self.inserts
            .iter()
            .any(|i| matches!(i, Insert::WaveformRepair(_)))
    }
    pub fn has_noise_restore(&self) -> bool {
        self.inserts
            .iter()
            .any(|i| matches!(i, Insert::NoiseRestore(_)))
    }
    pub fn has_dynamics(&self) -> bool {
        self.inserts
            .iter()
            .any(|i| matches!(i, Insert::Compressor(_)))
    }
    pub fn validate(&self) -> Result<(), String> {
        self.gain.validate()?;
        for d in self.channel_gain_db {
            validate_db(d)?;
        }
        if self.inserts.len() > 8 {
            return Err("a surround stage supports at most eight inserts".into());
        }
        for insert in &self.inserts {
            match insert {
                Insert::Compressor(c) => c.validate()?,
                Insert::NoiseRestore(c) => c.validate()?,
                Insert::Convolution(c) => c.validate()?,
                Insert::WaveformRepair(c) => c.validate()?,
                Insert::SpectralRepair(c) => c.validate()?,
                Insert::Multiband(c) => c.validate()?,
                Insert::Fir { coeffs, .. } => {
                    if coeffs.is_empty()
                        || coeffs.len() > 129
                        || coeffs.len() % 2 == 0
                        || coeffs.iter().any(|v| !v.is_finite() || v.abs() > 16.)
                        || coeffs.iter().zip(coeffs.iter().rev()).any(|(a, b)| a != b)
                    {
                        return Err("surround FIR needs 1..129 finite odd symmetric coefficients in -16..16 (integer latency compensation)".into());
                    }
                }
            }
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SpatialMode {
    MonoObject,
    #[default]
    StereoObjects,
}
/// Unwrapped horizontal azimuth. Positive angles are right of screen;
/// stereo spread separates the two original stereo input objects.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SpatialPose {
    pub azimuth_deg: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spread_deg: Option<f64>,
    pub lfe: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpatialKey {
    #[serde(
        deserialize_with = "read_clock_sample",
        serialize_with = "write_clock_sample"
    )]
    pub sample: u64,
    pub pose: SpatialPose,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SpatialPan {
    pub mode: SpatialMode,
    pub pose: SpatialPose,
    pub keys: Vec<SpatialKey>,
}
impl SpatialPan {
    fn validate_pose(&self, p: &SpatialPose) -> Result<(), String> {
        if !p.azimuth_deg.is_finite()
            || !(-3600. ..=3600.).contains(&p.azimuth_deg)
            || !p.lfe.is_finite()
            || !(0. ..=1.).contains(&p.lfe)
            || p.spread_deg
                .is_some_and(|s| !s.is_finite() || !(0. ..=180.).contains(&s))
        {
            return Err("spatial pose requires finite unwrapped azimuth -3600..3600, spread 0..180, LFE 0..1".into());
        }
        if self.mode == SpatialMode::MonoObject && p.spread_deg.is_some() {
            return Err("mono_object has no stereo spread".into());
        }
        Ok(())
    }
    pub fn validate(&self) -> Result<(), String> {
        self.validate_pose(&self.pose)?;
        if self.keys.len() > MAX_KEYS {
            return Err("too many spatial automation keys".into());
        }
        let mut previous = None;
        for k in &self.keys {
            self.validate_pose(&k.pose)?;
            if previous.is_some_and(|s| s >= k.sample) || k.sample > 48000 * 86400 * 30 {
                return Err(
                    "spatial keys need strictly increasing absolute 48k samples within 30 days"
                        .into(),
                );
            }
            previous = Some(k.sample);
        }
        Ok(())
    }
    /// As with the gain curve, keys hold before the first/after the last,
    /// and the unwrapped angle interpolates continuously without hidden
    /// shortest-path branch changes at ±180 degrees.
    pub fn at(&self, sample: u64) -> SpatialPose {
        let n = self.keys.partition_point(|k| k.sample <= sample);
        if n == 0 {
            return self.keys.first().map_or(self.pose, |k| k.pose);
        }
        let a = &self.keys[n - 1];
        let Some(b) = self.keys.get(n) else {
            return a.pose;
        };
        let t = (sample - a.sample) as f64 / (b.sample - a.sample) as f64;
        let lerp = |x: f64, y: f64| x + (y - x) * t;
        SpatialPose {
            azimuth_deg: lerp(a.pose.azimuth_deg, b.pose.azimuth_deg),
            spread_deg: if self.mode == SpatialMode::StereoObjects {
                Some(lerp(
                    a.pose.spread_deg.unwrap_or(60.),
                    b.pose.spread_deg.unwrap_or(60.),
                ))
            } else {
                None
            },
            lfe: lerp(a.pose.lfe, b.pose.lfe),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub track_id: String,
    pub source: Input,
    /// Explicitly opt into native tape pitch/rate + reverse playback.
    #[serde(default, skip_serializing_if = "is_false")]
    pub tape_conform: bool,
    /// Explicit shared six-channel film pitch preservation.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pitch_conform: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map: Option<Vec<Option<Speaker>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<Pan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spatial: Option<SpatialPan>,
    #[serde(default = "master")]
    pub bus: String,
    #[serde(default)]
    pub stage: Stage,
    #[serde(default)]
    pub sends: Vec<Send>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Submix {
    pub id: String,
    /// Explicitly omit this post-fader bus from the audible output. Its
    /// signal is still available as a named compressor key.
    #[serde(default, skip_serializing_if = "is_false")]
    pub detector_only: bool,
    #[serde(default = "master")]
    pub bus: String,
    #[serde(default)]
    pub stage: Stage,
    #[serde(default)]
    pub sends: Vec<Send>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    pub routes: Vec<Route>,
    #[serde(default)]
    pub buses: Vec<Submix>,
    #[serde(default)]
    pub master: Stage,
    #[serde(default)]
    pub limiter_ceiling_db: Option<f64>,
}
impl Graph {
    pub fn convolutions(&self) -> impl Iterator<Item = &Convolution> {
        std::iter::once(&self.master)
            .chain(self.routes.iter().map(|r| &r.stage))
            .chain(self.buses.iter().map(|b| &b.stage))
            .flat_map(|s| s.inserts.iter())
            .filter_map(|i| {
                if let Insert::Convolution(c) = i {
                    Some(c)
                } else {
                    None
                }
            })
    }
    pub fn uses_convolution(&self) -> bool {
        self.convolutions().next().is_some()
    }
    pub fn validate_assets(&self, assets: &BTreeMap<String, Asset>) -> Result<(), String> {
        for c in self.convolutions() {
            if !assets.contains_key(&c.asset_id) {
                return Err(format!("missing convolution IR asset '{}'", c.asset_id));
            }
        }
        Ok(())
    }
    pub fn uses_pitch_conform(&self) -> bool { self.routes.iter().any(|r|r.pitch_conform) }
    pub fn uses_tape_conform(&self) -> bool { self.routes.iter().any(|r|r.tape_conform) }
    pub fn uses_spatial(&self) -> bool {
        self.routes.iter().any(|r| r.spatial.is_some())
    }
    pub fn uses_multiband(&self) -> bool {
        self.master.has_multiband()
            || self.routes.iter().any(|r| r.stage.has_multiband())
            || self.buses.iter().any(|b| b.stage.has_multiband())
    }

    pub fn spectral_repairs(&self) -> impl Iterator<Item=(&'static str,&str,usize,&SpectralRepair)> {
        std::iter::once(("master",MASTER,&self.master))
            .chain(self.routes.iter().map(|r|("route",r.track_id.as_str(),&r.stage)))
            .chain(self.buses.iter().map(|b|("submix",b.id.as_str(),&b.stage)))
            .flat_map(|(kind,id,stage)|stage.inserts.iter().enumerate().filter_map(move |(i,x)|{
                if let Insert::SpectralRepair(c)=x {Some((kind,id,i,c))}else{None}
            }))
    }
    pub fn uses_spectral_repair(&self)->bool{
        self.master.has_spectral_repair()||self.routes.iter().any(|r|r.stage.has_spectral_repair())||self.buses.iter().any(|b|b.stage.has_spectral_repair())
    }
    /// Offline structural validation only. The actual PCM format, native
    /// clock and exact complete source identities are checked on private
    /// copies at spectral programme export; do not require online media to
    /// open a project. A graph cannot silently consume a proxy or nested
    /// source, including muted/sidechain routes the editor may unmute later.
    pub fn validate_spectral_project(&self,p:&Project)->Result<(),String>{
        if !self.uses_spectral_repair(){return Ok(());}
        let t=p.duration()*p.fps;
        if !p.fps.is_finite()||p.fps<=0.||!t.is_finite()||t<1.||t>usize::MAX as f64 {
            return Err("spectral repair requires a finite nonempty full programme clock".into());
        }
        let frames=crate::render::sample_clock::frame_span(0,t.round() as usize,p.fps).end as u64;
        for (_,_,_,c) in self.spectral_repairs(){c.validate_span(0,frames)?;}
        let mut ids=BTreeSet::new();
        for r in &self.routes{
            if r.tape_conform||r.pitch_conform {return Err("spectral repair profile requires direct native 48k PCM without tape/pitch conform".into());}
            let t=p.tracks.iter().find(|t|t.id==r.track_id).ok_or("spectral repair missing routed track")?;
            if p.track_mix.get(&t.id).is_some_and(|m|!m.effects.is_empty()||m.pan!=0.){
                return Err("spectral repair profile refuses legacy track inserts; author graph inserts instead".into());
            }
            for c in &t.clips{
                let Source::Media{asset}=&c.source else{return Err("spectral repair requires only direct audio media on routed tracks; no nested/procedural sources".into());};
                if c.speed!=1.||!matches!(c.time_mode,TimeMode::Normal)||c.time_remap.is_some()||c.speed_curve.is_some()||c.analytic_speed_curve.is_some()
                    ||c.audio.reverse||!c.audio.effects.is_empty()||c.audio.native_pcm_clock.is_some()
                    ||c.reverse_picture.is_some()||c.native_vfr_timewarp.is_some()
                    ||c.audio.lead!=0.||c.audio.tail!=0.||crate::av_link::is_member(p,&c.id){
                    return Err("spectral repair requires direct forward audio without retime, linked/J/L edges, legacy clip insert or other native clock override".into());
                }
                let a=&c.audio;
                if a.pitch!=0.||a.highpass!=0.||a.lowpass!=0.||a.denoise!=0.||a.compress||a.compress_amount!=1.
                    ||a.echo!=0.||a.speech_level!=0.||a.pan.base!=0.||!a.pan.keys.is_empty()||!a.pan.expr.is_empty(){
                    return Err("spectral repair refuses nondefault legacy clip DSP/pan; use explicitly authored graph inserts".into());
                }
                let (record,_,count)=spectral_clip_window(c)?;
                if record.checked_add(count).is_none_or(|v|v>frames){
                    return Err("spectral repair direct record clip extends beyond exact full programme".into());
                }
                ids.insert(asset.as_str());
            }
        }
        for c in self.convolutions(){
            let pin=p.editorial.pinned_media.get(&c.asset_id).ok_or("spectral repair requires the convolution IR's complete original media pin")?;
            if pin.sha256!=c.sha256{return Err("spectral repair convolution IR pin differs from authored IR digest".into());}
            ids.insert(c.asset_id.as_str());
        }
        if ids.is_empty()||ids.len()>64{return Err("spectral repair requires 1..64 direct original audio sources".into());}
        let mut bytes=0u64;
        for id in ids{
            let a=p.assets.get(id).ok_or("spectral repair missing routed original")?;
            let pin=p.editorial.pinned_media.get(id).ok_or("spectral repair requires every routed direct audio original fully pinned")?;
            let dep=p.deps.as_ref().and_then(|d|d.get(&a.path)).ok_or("spectral repair original needs full reviewed dependency identity")?;
            if a.width!=0||a.height!=0||p.proxies.entries.contains_key(id)||!matches!(pin.extension.as_str(),"wav"|"wave")
                ||crate::media_pins::extension(&a.path)?!=pin.extension||pin.width!=0||pin.height!=0
                ||pin.duration!=a.duration||pin.fps!=a.fps||pin.sha256.len()!=64||!pin.sha256.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))
                ||dep.sha256!=pin.sha256||dep.size!=pin.bytes||dep.hash_mode!="full"
                ||!(44..=MAX_SPECTRAL_ASSET_BYTES).contains(&pin.bytes){
                return Err("spectral repair requires bounded audio-only direct pinned WAVE originals, no proxies or inconsistent identity".into());
            }
            bytes=bytes.checked_add(pin.bytes).ok_or("spectral repair source snapshot budget overflow")?;
        }
        if bytes>MAX_SPECTRAL_SOURCE_BYTES{return Err("spectral repair aggregate exact source snapshot budget exceeded".into());}
        Ok(())
    }
    pub fn uses_waveform_repair(&self) -> bool {
        self.master.has_waveform_repair()
            || self.routes.iter().any(|r| r.stage.has_waveform_repair())
            || self.buses.iter().any(|b| b.stage.has_waveform_repair())
    }
    pub fn uses_noise_restore(&self) -> bool {
        self.master.has_noise_restore()
            || self.routes.iter().any(|r| r.stage.has_noise_restore())
            || self.buses.iter().any(|b| b.stage.has_noise_restore())
    }
    pub fn uses_dynamics(&self) -> bool {
        self.master.has_dynamics()
            || self.routes.iter().any(|r| r.stage.has_dynamics())
            || self
                .buses
                .iter()
                .any(|b| b.detector_only || b.stage.has_dynamics())
    }
    pub fn key_buses(&self) -> BTreeSet<&str> {
        self.master
            .key_buses()
            .chain(self.buses.iter().flat_map(|b| b.stage.key_buses()))
            .collect()
    }
    pub fn routed_track(&self, id: &str) -> bool {
        self.routes.iter().any(|r| r.track_id == id)
    }
    /// Validate references, complete bounded graph and topology before saving.
    /// Kahn order is stable by declared bus array index; no recursive cycles
    /// and no accidental repeated destinations masquerading as a send.
    pub fn validate(&self, tracks: &[Track]) -> Result<Vec<usize>, String> {
        self.master.validate()?;

        let mut spectral_work=0u64;let mut spectral_count=0;
        for (_,_,_,c) in self.spectral_repairs(){
            c.validate()?;spectral_count+=1;
            spectral_work=spectral_work.checked_add(c.work_upper()?).ok_or("spectral repair graph work overflow")?;
        }
        if spectral_count>8||spectral_work>MAX_SPECTRAL_WORK{return Err("spectral repair graph supports at most eight inserts and bounded aggregate FFT/bin work".into());}
        if self.convolutions().count() > 16 {
            return Err("surround graph supports at most sixteen convolution inserts".into());
        }
        if std::iter::once(&self.master)
            .chain(self.routes.iter().map(|r| &r.stage))
            .chain(self.buses.iter().map(|b| &b.stage))
            .flat_map(|s| s.inserts.iter())
            .filter(|i| matches!(i, Insert::Multiband(_)))
            .count()
            > 16
        {
            return Err("surround graph supports at most sixteen multiband inserts".into());
        }
        if std::iter::once(&self.master)
            .chain(self.routes.iter().map(|r| &r.stage))
            .chain(self.buses.iter().map(|b| &b.stage))
            .flat_map(|s| s.inserts.iter())
            .filter(|i| matches!(i, Insert::WaveformRepair(_)))
            .count()
            > 16
        {
            return Err("surround graph supports at most sixteen waveform repair inserts".into());
        }
        if self
            .limiter_ceiling_db
            .is_some_and(|d| !d.is_finite() || !(-24.0..=0.).contains(&d))
        {
            return Err("linked surround limiter_ceiling_db must be -24..0".into());
        }
        if self.routes.is_empty() || self.routes.len() > 128 || self.buses.len() > MAX_BUSES {
            return Err(
                "surround graph requires 1..128 track routes and at most 16 submixes".into(),
            );
        }
        let mut nodes = BTreeMap::new();
        for (i, b) in self.buses.iter().enumerate() {
            if b.id.is_empty()
                || b.id.len() > 80
                || b.id == MASTER
                || nodes.insert(b.id.as_str(), i).is_some()
            {
                return Err("invalid or duplicate surround submix ID".into());
            }
            b.stage.validate()?;
            if b.detector_only && (b.bus != MASTER || !b.sends.is_empty()) {
                return Err("detector-only bus cannot have audible destinations or sends".into());
            }
        }
        let key_buses = self.key_buses();
        for key in &key_buses {
            if !nodes.contains_key(key) {
                return Err(format!("unknown compressor key bus '{key}'"));
            }
        }
        for b in &self.buses {
            if b.detector_only && !key_buses.contains(b.id.as_str()) {
                return Err(format!(
                    "detector-only bus '{}' is not used by any compressor",
                    b.id
                ));
            }
        }
        let outputs = |primary: &str, sends: &[Send]| -> Result<Vec<usize>, String> {
            if sends.len() > 8 {
                return Err("at most eight post-fader sends per stage".into());
            }
            let mut unique = BTreeSet::new();
            let mut out = Vec::new();
            for (dst, gain) in std::iter::once((primary, None))
                .chain(sends.iter().map(|s| (s.bus.as_str(), Some(&s.gain))))
            {
                if !unique.insert(dst) {
                    return Err(format!("duplicate output/send '{dst}'"));
                }
                if let Some(g) = gain {
                    g.validate()?;
                }
                if dst != MASTER {
                    out.push(
                        *nodes
                            .get(dst)
                            .ok_or_else(|| format!("unknown surround destination '{dst}'"))?,
                    );
                }
            }
            Ok(out)
        };
        let mut used = BTreeSet::new();
        for r in &self.routes {
            if !used.insert(r.track_id.as_str())
                || tracks.iter().filter(|t| t.id == r.track_id).count() != 1
            {
                return Err(format!(
                    "surround route has missing, duplicate or ambiguous track '{}'",
                    r.track_id
                ));
            }
            if r.pitch_conform && (r.source != Input::Native5_1 || r.tape_conform) { return Err("native pitch_conform requires native_5_1 and excludes tape_conform".into()); }
            if r.tape_conform && r.source != Input::Native5_1 { return Err("native tape_conform is only supported on native_5_1 routes".into()); }
            r.stage.validate()?;
            if r.stage.key_buses().next().is_some() {
                return Err("external compressor key_bus is supported only on a submix or master; route into a named submix first".into());
            }
            outputs(&r.bus, &r.sends)?;
            if let Some(spatial) = &r.spatial {
                if r.source != Input::StereoMix || r.map.is_some() || r.pan.is_some() {
                    return Err("moving spatial panner requires stereo_mix ingress and excludes static map/pan".into());
                }
                spatial.validate()?;
            }
            let n = if r.source == Input::Native5_1 { 6 } else { 2 };
            if let Some(m) = &r.map {
                if m.len() != n || r.pan.is_some() {
                    return Err(format!(
                        "{}: map has wrong channel count or is combined with pan",
                        r.track_id
                    ));
                }
            }
            if let Some(p) = &r.pan {
                for (v, min) in [(p.x, -1.), (p.y, -1.), (p.center, 0.), (p.lfe, 0.)] {
                    if v.is_some_and(|v| !v.is_finite() || v < min || v > 1.) {
                        return Err("surround pan values outside supported range".into());
                    }
                }
            }
        }
        let mut indegree = vec![0usize; self.buses.len()];
        let mut edges = vec![BTreeSet::new(); self.buses.len()];
        for (i, b) in self.buses.iter().enumerate() {
            if !b.detector_only {
                edges[i].extend(outputs(&b.bus, &b.sends)?);
            }
            for key in b.stage.key_buses() {
                // Process the post-fader key before its consumer. A path
                // back via audio/send or key edges would be feedback.
                edges[nodes[key]].insert(i);
            }
        }
        for edge in &edges {
            for &j in edge {
                indegree[j] += 1;
            }
        }
        let mut ready: BTreeSet<usize> = indegree
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| (v == 0).then_some(i))
            .collect();
        let mut order = Vec::with_capacity(self.buses.len());
        while let Some(i) = ready.pop_first() {
            order.push(i);
            for &j in &edges[i] {
                indegree[j] -= 1;
                if indegree[j] == 0 {
                    ready.insert(j);
                }
            }
        }
        if order.len() != self.buses.len() {
            return Err("surround routing cycle/feedback is not allowed".into());
        }
        Ok(order)
    }
}

#[cfg(test)]
mod dynamics_graph_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn typed_sidechain_dependency_is_ordered_and_feedback_refused() {
        let tracks: Vec<Track> =
            serde_json::from_value(json!([{"id":"bed","clips":[]},{"id":"dialog","clips":[]}]))
                .unwrap();
        let g:Graph=serde_json::from_value(json!({
            "routes":[{"track_id":"bed","source":"stereo_mix","bus":"compress"},
                     {"track_id":"dialog","source":"stereo_mix","bus":"key"}],
            "buses":[{"id":"compress","stage":{"inserts":[{"kind":"compressor","key_bus":"key","detector":"rms"}]}},
                     {"id":"key","detector_only":true}]
        })).unwrap();
        assert!(g.uses_dynamics());
        assert_eq!(g.validate(&tracks).unwrap(), vec![1, 0]);
        let serialized = serde_json::to_value(&g).unwrap();
        let reload: Graph = serde_json::from_value(serialized.clone()).unwrap();
        assert_eq!(reload.validate(&tracks).unwrap(), vec![1, 0]);
        assert_eq!(serde_json::to_value(reload).unwrap(), serialized);
        let mut feedback = g.clone();
        feedback.buses[0].bus = "key".into();
        assert!(feedback.validate(&tracks).unwrap_err().contains("cycle"));
        let mut feedback = g.clone();
        feedback.buses[1]
            .stage
            .inserts
            .push(Insert::Compressor(Compressor {
                key_bus: Some("compress".into()),
                ..Default::default()
            }));
        assert!(feedback.validate(&tracks).unwrap_err().contains("cycle"));
        let mut invalid = g.clone();
        invalid.buses[1].sends.push(Send {
            bus: MASTER.into(),
            gain: Gain::default(),
        });
        assert!(invalid
            .validate(&tracks)
            .unwrap_err()
            .contains("detector-only"));
        let mut invalid = g.clone();
        invalid.routes[0].stage.inserts = g.buses[0].stage.inserts.clone();
        assert!(invalid
            .validate(&tracks)
            .unwrap_err()
            .contains("only on a submix"));
        let mut invalid = g.clone();
        invalid.buses[0].stage.inserts = vec![Insert::Compressor(Compressor {
            key_bus: Some("missing".into()),
            ..Default::default()
        })];
        assert!(invalid
            .validate(&tracks)
            .unwrap_err()
            .contains("unknown compressor"));
        let old: Graph = serde_json::from_value(json!({
            "routes":[{"track_id":"bed","source":"stereo_mix","bus":"ordinary"}],
            "buses":[{"id":"ordinary"}]
        }))
        .unwrap();
        assert!(!old.uses_dynamics());
        assert!(serde_json::to_value(&old).unwrap()["buses"][0]
            .get("detector_only")
            .is_none());
    }
}

#[cfg(test)]
mod noise_graph_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn persisted_noise_profile_requires_exact_interval_and_large_clock_roundtrip() {
        let t: Vec<Track> = serde_json::from_value(json!([{"id":"track","clips":[]}])).unwrap();
        let g:Graph=serde_json::from_value(json!({
            "routes":[{"track_id":"track","source":"stereo_mix","stage":{"inserts":[
                {"kind":"noise_restore","noise_start_sample":"172800000","noise_end_sample":"172824000"}
            ]}}]
        })).unwrap();
        assert!(g.uses_noise_restore());
        assert!(!g.uses_dynamics());
        g.validate(&t).unwrap();
        let v = serde_json::to_value(&g).unwrap();
        assert_eq!(
            v["routes"][0]["stage"]["inserts"][0]["noise_start_sample"],
            "172800000"
        );
        let back: Graph = serde_json::from_value(v).unwrap();
        assert!(back.uses_noise_restore());
        back.validate(&t).unwrap();
        let missing: Result<Insert, _> =
            serde_json::from_value(json!({"kind":"noise_restore","noise_start_sample":0}));
        assert!(missing.is_err());
        let mut bad = g.clone();
        if let Insert::NoiseRestore(n) = &mut bad.routes[0].stage.inserts[0] {
            n.noise_end_sample = n.noise_start_sample + 4;
        }
        assert!(bad
            .validate(&t)
            .unwrap_err()
            .contains("8 complete FFT windows"));
    }
}

#[cfg(test)]
mod waveform_repair_graph_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn repair_large_absolute_sample_clock_roundtrips_and_invalid_geometry_is_refused() {
        let tracks: Vec<Track> =
            serde_json::from_value(json!([{"id":"track","clips":[]}])).unwrap();
        let g:Graph=serde_json::from_value(json!({
            "routes":[{"track_id":"track","source":"stereo_mix","stage":{"inserts":[
                {"kind":"waveform_repair","regions":[{"start_sample":"172800000","end_sample":"172800021"}],"speakers":["FL","FR"]}
            ]}}]
        })).unwrap();
        assert!(g.uses_waveform_repair());
        assert!(!g.uses_convolution());
        g.validate(&tracks).unwrap();
        let v = serde_json::to_value(&g).unwrap();
        let r = &v["routes"][0]["stage"]["inserts"][0]["regions"][0];
        assert_eq!(r["start_sample"], "172800000");
        let reload: Graph = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(serde_json::to_value(reload).unwrap(), v);
        let mut b = g.clone();
        if let Insert::WaveformRepair(c) = &mut b.routes[0].stage.inserts[0] {
            c.regions.push(RepairRegion {
                start_sample: 172800030,
                end_sample: 172800031,
            });
        }
        assert!(b.validate(&tracks).unwrap_err().contains("nonoverlapping"));
    }
}

#[cfg(test)]
mod multiband_graph_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn typed_multiband_persists_and_refuses_external_key_or_unselected_detector() {
        let tracks: Vec<Track> =
            serde_json::from_value(json!([{"id":"track","clips":[]}])).unwrap();
        let g: Graph = serde_json::from_value(json!({
            "routes":[{"track_id":"track","source":"stereo_mix","stage":{"inserts":[
                {"kind":"multiband","crossovers_hz":[120,2500],"speakers":["FL","FR"],
                  "bands":[{},{"compressor":{"threshold_db":-20,"detector_speakers":["FL"]}},{}]}
            ]}}]
        }))
        .unwrap();
        assert!(g.uses_multiband());
        g.validate(&tracks).unwrap();
        let v = serde_json::to_value(&g).unwrap();
        let mut other: Graph = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(serde_json::to_value(&other).unwrap(), v);
        if let Insert::Multiband(c) = &mut other.routes[0].stage.inserts[0] {
            c.bands[1].compressor.as_mut().unwrap().key_bus = Some("other".into());
        }
        assert!(other
            .validate(&tracks)
            .unwrap_err()
            .contains("internal band detector"));
        let mut other = g;
        if let Insert::Multiband(c) = &mut other.routes[0].stage.inserts[0] {
            c.bands[1].compressor.as_mut().unwrap().detector_speakers = vec![Speaker::FC];
        }
        assert!(other.validate(&tracks).unwrap_err().contains("subset"));
    }
}

#[cfg(test)]
mod spatial_graph_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn absolute_spatial_key_interpolation_roundtrip_unwrapped_angles_and_invalid_sources() {
        let tracks: Vec<Track> =
            serde_json::from_value(json!([{"id":"track","clips":[]}])).unwrap();
        let g: Graph = serde_json::from_value(json!({
            "routes":[{"track_id":"track","source":"stereo_mix","spatial":{
                "mode":"stereo_objects","keys":[
                    {"sample":"172800000","pose":{"azimuth_deg":350,"spread_deg":60}},
                    {"sample":"172848000","pose":{"azimuth_deg":370,"spread_deg":20,"lfe":1}}
                ]
            }}]
        }))
        .unwrap();
        g.validate(&tracks).unwrap();
        assert!(g.uses_spatial());
        let p = g.routes[0].spatial.as_ref().unwrap();
        assert_eq!(p.at(172799999).azimuth_deg, 350.);
        assert_eq!(p.at(172824000).azimuth_deg, 360.);
        assert_eq!(p.at(172824000).spread_deg, Some(40.));
        assert_eq!(p.at(172824000).lfe, 0.5);
        assert_eq!(p.at(172848001).azimuth_deg, 370.);
        let v = serde_json::to_value(&g).unwrap();
        assert_eq!(v["routes"][0]["spatial"]["keys"][0]["sample"], "172800000");
        let back: Graph = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(serde_json::to_value(back).unwrap(), v);
        let mut bad = g.clone();
        bad.routes[0].source = Input::Native5_1;
        assert!(bad.validate(&tracks).unwrap_err().contains("stereo_mix"));
        let mut bad = g.clone();
        bad.routes[0].pan = Some(Pan::default());
        assert!(bad.validate(&tracks).unwrap_err().contains("excludes"));
        let mut bad = g.clone();
        bad.routes[0].spatial.as_mut().unwrap().mode = SpatialMode::MonoObject;
        assert!(bad
            .validate(&tracks)
            .unwrap_err()
            .contains("no stereo spread"));
        let mut bad = g;
        let p = bad.routes[0].spatial.as_mut().unwrap();
        p.keys[1].sample = p.keys[0].sample;
        assert!(bad
            .validate(&tracks)
            .unwrap_err()
            .contains("strictly increasing"));
    }
}
