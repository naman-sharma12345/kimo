//! Verified finite exposure of genuine high-rate original deep scenes.
//! Solve only simultaneous original records in each phase; never combine
//! depths across time. Integer response normalization is rounded once.
use super::*;

const MODEL: &str = "reviewed_native_chromatic_deep_shutter_exposure_v1";
const SCHEMA: &str = "kimo.verified-chromatic-deep-shutter.1";
const SHUTTER_TAG: &[u8] = b"kimoDeepShutterProfile";
const MAX_PLATES: usize = 4;
const MAX_PHASES: usize = 8;
const MAX_WEIGHT: u32 = 65535;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Phase {
    bin: usize,
    source_frame: i64,
    sources: Vec<Source>,
    opaque_background: Option<grade::Background>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputFrame {
    frame: i64,
    phases: Vec<Phase>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShutterShot {
    output_dir: PathBuf,
    width: u32,
    height: u32,
    first_frame: i64,
    rate: Rate,
    source_first_frame: i64,
    source_rate: Rate,
    source_bins_per_frame: usize,
    shutter_open_bin: usize,
    shutter_close_bin: usize,
    exposure_response_weights: Vec<u32>,
    gamut: usize,
    reference_white_nits: f64,
    association: String,
    overlap_model: String,
    coincident_points: String,
    phase_model: String,
    #[serde(default)]
    named_plate_ledgers: bool,
    plates: Vec<Layer>,
    frames: Vec<OutputFrame>,
}
impl ShutterShot {
    fn spec(&self) -> SequencePackageSpec {
        SequencePackageSpec {
            width: self.width,
            height: self.height,
            first_frame: self.first_frame,
            rate_num: self.rate.num,
            rate_den: self.rate.den,
            gamut: self.gamut,
            reference_white_nits: self.reference_white_nits,
            frame_count: self.frames.len(),
        }
    }
    fn source_spec(&self, frame: i64) -> SequencePackageSpec {
        let mut s = self.spec();
        s.first_frame = frame;
        s.frame_count = 1;
        s.rate_num = self.source_rate.num;
        s.rate_den = self.source_rate.den;
        s
    }
    fn source_frame(&self, i: usize, bin: usize) -> Res<i64> {
        self.source_first_frame
            .checked_add(i64::try_from(
                i.checked_mul(self.source_bins_per_frame)
                    .and_then(|v| v.checked_add(bin))
                    .ok_or("shutter source index overflow")?,
            )?)
            .ok_or_else(|| "shutter original source frame overflow".into())
    }
    fn phase_shot(&self, phase: &Phase) -> Res<Shot> {
        // Reuse only the shape/roles/path/hash admission of an ordinary
        // one-frame shot, not its restricted editorial output-rate table.
        // Actual original high-rate phase clock is separately checked below
        // and against physical header marks during native intake.
        let mut s: Shot = serde_json::from_value(
            json!({"output_dir":self.output_dir,"width":self.width,"height":self.height,
            "first_frame":0,"rate":{"num":self.rate.num,"den":self.rate.den},"gamut":self.gamut,"reference_white_nits":self.reference_white_nits,
            "association":self.association,"overlap_model":self.overlap_model,"coincident_points":self.coincident_points,"plates":self.plates,
            "frames":[{"frame":0,"sources":phase.sources,"opaque_background":phase.opaque_background}]}),
        )?;
        s.admit(None)?;
        Ok(s)
    }
    fn view(&self, l: &Layer) -> Request {
        Request {
            output_dir: self.output_dir.clone(),
            width: self.width,
            height: self.height,
            first_frame: self.source_first_frame,
            rate: Rate {
                num: self.source_rate.num,
                den: self.source_rate.den,
            },
            gamut: self.gamut,
            reference_white_nits: self.reference_white_nits,
            association: self.association.clone(),
            overlap_model: self.overlap_model.clone(),
            coincident_points: self.coincident_points.clone(),
            source_part_index: None,
            id_channel: l.id_channel.clone().unwrap_or_default(),
            id_high_channel: l.id_high_channel.clone(),
            selection: vec![],
            frames: vec![],
        }
    }
    fn admit(&mut self) -> Res<(u32, bool)> {
        self.spec().validate()?;
        let k = self.source_bins_per_frame;
        if self.frames.len() > MAX_FRAMES
            || !(2..=MAX_PHASES).contains(&k)
            || self.width > 4096
            || self.height > 4096
            || !(2..=MAX_PLATES).contains(&self.plates.len())
            || self.phase_model != "reviewed_held_source_bin_representatives"
            || self.shutter_open_bin >= self.shutter_close_bin
            || self.shutter_close_bin > k
            || self.shutter_close_bin - self.shutter_open_bin < 2
            || self.exposure_response_weights.len()
                != self.shutter_close_bin - self.shutter_open_bin
            || self
                .exposure_response_weights
                .iter()
                .any(|w| *w == 0 || *w > MAX_WEIGHT)
            || self.source_rate.num <= 0
            || self.source_rate.den <= 0
        {
            return err("reviewed shutter requires aligned whole open bins, positive bounded integer response, exact source rate integer multiple of output, and explicit held original bin representatives");
        }
        // The source high-rate grid intentionally exceeds normal editorial
        // output rates (e.g. 72000/1001 or 96 fps). Derive its canonical
        // reduced rational directly from the already verified output clock.
        let n = self
            .rate
            .num
            .checked_mul(k as i64)
            .ok_or("shutter source rate overflow")?;
        let mut a = n;
        let mut b = self.rate.den;
        while b != 0 {
            let r = a % b;
            a = b;
            b = r;
        }
        if (self.source_rate.num, self.source_rate.den) != (n / a, self.rate.den / a)
            || i32::try_from(self.source_rate.num).is_err()
            || i32::try_from(self.source_rate.den).is_err()
        {
            return err("reviewed shutter original source rate must be exact reduced integer multiple of the output clock");
        }
        // Original physical clock markers are signed I32, not ordinary
        // editorial package frame rows. Validate the entire source grid.
        let last = self.source_frame(self.frames.len() - 1, k - 1)?;
        if self.source_first_frame < 0 || i32::try_from(last).is_err() {
            return err(
                "reviewed shutter original physical frame grid exceeds native I32 clock range",
            );
        }
        self.plates.sort_by(|a, b| a.name.cmp(&b.name));
        let active = self.exposure_response_weights.len();
        let finishing = self
            .frames
            .first()
            .and_then(|f| f.phases.first())
            .is_some_and(|p| p.opaque_background.is_some());
        let area = u64::from(self.width) * u64::from(self.height) * self.frames.len() as u64;
        let visits = area
            .checked_mul((active * (self.plates.len() + usize::from(finishing))) as u64)
            .ok_or("shutter aggregate visit overflow")?;
        let utility_fields = 7 + if self.named_plate_ledgers {
            self.plates.len() * 7
        } else {
            0
        };
        if visits > MAX_PIXELS.min(crate::resource_limits::current().max_samples)
            || area
                .checked_mul((utility_fields * 4 + if finishing { 16 } else { 0 }) as u64)
                .is_none_or(|v| v > TOTAL_OUTPUT)
        {
            return err("reviewed shutter aggregate native raster visit/output limit exceeded");
        }
        let mut paths = BTreeSet::new();
        let mut encoded = MAX_BYTES;
        for (i, frame) in self.frames.iter().enumerate() {
            if frame.frame != self.first_frame + i as i64 || frame.phases.len() != active {
                return err("reviewed shutter requires exact contiguous output frames and every active phase bin");
            }
            for (j, p) in frame.phases.iter().enumerate() {
                let bin = self.shutter_open_bin + j;
                if p.bin != bin
                    || p.source_frame != self.source_frame(i, bin)?
                    || p.opaque_background.is_some() != finishing
                {
                    return err("reviewed shutter explicit source frame and aligned phase bin clock mismatch or missing reviewed backing");
                }
                // Reuse the existing reviewed single-time admission, which
                // checks all original IDs, roles, source path/hash syntax,
                // and same-file disjoint named multipart selection.
                self.phase_shot(p)?;
                let mut phase_paths = BTreeSet::new();
                for src in &p.sources {
                    if phase_paths.insert(&src.source_path) {
                        if !paths.insert(&src.source_path) {
                            return err("reviewed shutter original path reused across time phases");
                        }
                        encoded = encoded
                            .checked_sub(src.bytes)
                            .ok_or("reviewed shutter aggregate encoded input limit")?;
                    }
                }
                if let Some(b) = &p.opaque_background {
                    if !paths.insert(&b.path) {
                        return err("reviewed shutter backing path reused across time phases or original parts");
                    }
                    encoded = encoded
                        .checked_sub(b.bytes)
                        .ok_or("reviewed shutter aggregate encoded input limit")?;
                }
            }
        }
        let denominator = self
            .exposure_response_weights
            .iter()
            .try_fold(0u32, |a, b| {
                a.checked_add(*b).ok_or("shutter response sum overflow")
            })?;
        Ok((denominator, finishing))
    }
}

// Store a precisely scaled expansion, never first round an original phase's
// FLOAT image. Multiplication by an admitted integer response weight captures
// its exact binary64 product and residual, within the existing expansion scale.
fn add_response(dst: &mut Sum, src: &Sum, w: u32, work: &mut usize) -> Res<()> {
    let w = f64::from(w);
    for &x in &src.parts[..src.n] {
        let p = x * w;
        if !p.is_finite() {
            return err("native shutter expansion response overflow");
        }
        dst.add(p, work)?;
        dst.add(x.mul_add(w, -p), work)?;
    }
    Ok(())
}
// Exact rational division by the small integer total exposure response:
// f32 adjacent midpoints (including the overflow midpoint) times the bounded
// integer total fit exactly in binary64. Compare the original scaled
// expansion with each midpoint×denominator before the final nearest/even
// FLOAT decision. A binary64 approximated quotient is only a search seed.
pub(super) fn normalized(s: &Sum, den: u32, work: &mut usize) -> Res<f32> {
    use std::cmp::Ordering as Cmp;
    if den == 0 || den > MAX_WEIGHT * MAX_PHASES as u32 {
        return err("invalid shutter exact normalization divisor");
    }
    let sign = s.sign();
    if sign == Cmp::Equal {
        return Ok(0.);
    }
    let negative = sign == Cmp::Less;
    let sb = if negative { 0x8000_0000 } else { 0 };
    let d = f64::from(den);
    let mut bits = ((s.value() / d).abs() as f32).to_bits();
    for _ in 0..3 {
        if bits > MAX_FLOAT_BITS {
            if s.compare_abs(OVERFLOW_MIDPOINT * d, negative, work)? == Cmp::Less {
                bits = MAX_FLOAT_BITS;
                continue;
            }
            return err("native shutter normalized exposure exceeds finite FLOAT storage");
        }
        let cur = f64::from(f32::from_bits(bits));
        if bits > 0 {
            let lower = (cur + f64::from(f32::from_bits(bits - 1))) * 0.5 * d;
            let cmp = s.compare_abs(lower, negative, work)?;
            if cmp == Cmp::Less || (cmp == Cmp::Equal && bits & 1 != 0) {
                bits -= 1;
                continue;
            }
        }
        let upper = if bits == MAX_FLOAT_BITS {
            OVERFLOW_MIDPOINT
        } else {
            (cur + f64::from(f32::from_bits(bits + 1))) * 0.5
        } * d;
        let cmp = s.compare_abs(upper, negative, work)?;
        if cmp == Cmp::Greater || (cmp == Cmp::Equal && bits & 1 != 0) {
            if bits == MAX_FLOAT_BITS {
                return err("native shutter normalized exposure exceeds finite FLOAT storage");
            }
            bits += 1;
            continue;
        }
        return Ok(f32::from_bits(bits | sb));
    }
    err("native shutter exact rational FLOAT rounding candidate failed to converge")
}
#[derive(Clone, Copy)]
enum FieldKind {
    Rad(usize, usize),
    Abs(usize, usize),
    Light(usize),
    Trans(usize),
}
struct FieldSpec {
    channel: FlatAovChannel,
    kind: FieldKind,
}
fn fields(q: &ShutterShot) -> Vec<FieldSpec> {
    let mut v = Vec::new();
    let mut field = |name: String, kind, linear| {
        v.push(FieldSpec {
            channel: FlatAovChannel {
                name,
                p_linear: linear,
            },
            kind,
        })
    };
    for k in 0..4 {
        field(format!("exposure.T{}", C[k]), FieldKind::Trans(k), true);
        if k < 3 {
            field(format!("exposure.L{}", C[k]), FieldKind::Light(k), false);
        }
        if q.named_plate_ledgers {
            for (i, l) in q.plates.iter().enumerate() {
                field(
                    format!("abs.{}.{}", l.name, C[k]),
                    FieldKind::Abs(i, k),
                    true,
                );
                if k < 3 {
                    field(
                        format!("rad.{}.{}", l.name, C[k]),
                        FieldKind::Rad(i, k),
                        false,
                    );
                }
            }
        }
    }
    v.sort_by(|a, b| a.channel.name.cmp(&b.channel.name));
    v
}
#[derive(Default, Serialize)]
struct ExposureStats {
    total_original_points: u64,
    total_original_volumes: u64,
    max_simultaneous_original_samples: usize,
    max_phase_f64_absorption_closure_error: f64,
    max_integrated_f64_absorption_closure_error: f64,
    max_integrated_stored_absorption_closure_error: f64,
    exact_constant_unaffected_backing_pixels: u64,
}
struct Acc {
    rad: [[Sum; 3]; MAX_PLATES],
    abs: [[Sum; 4]; MAX_PLATES],
    light: [Sum; 3],
    trans: [Sum; 4],
    total_abs: [Sum; 4],
    beauty: [Sum; 3],
    first_backing: Option<[f32; 4]>,
    constant_unaffected: bool,
    any_original_records: bool,
}
impl Default for Acc {
    fn default() -> Self {
        Self {
            rad: [[Sum::default(); 3]; MAX_PLATES],
            abs: [[Sum::default(); 4]; MAX_PLATES],
            light: [Sum::default(); 3],
            trans: [Sum::default(); 4],
            total_abs: [Sum::default(); 4],
            beauty: [Sum::default(); 3],
            first_backing: None,
            constant_unaffected: true,
            any_original_records: false,
        }
    }
}
impl Acc {
    fn phase(
        &mut self,
        records: &[Record],
        plate_count: usize,
        weight: u32,
        named: bool,
        b: Option<&[f32]>,
        work: &mut usize,
        stats: &mut ExposureStats,
        samples: &mut Vec<Sample>,
        weights: &mut Vec<f64>,
    ) -> Res<()> {
        if records.len() > PER_PIXEL {
            return err("reviewed shutter same-time combined pixel exceeds native sample limit");
        }
        if b.is_some_and(|b| b.len() != 4 || b[3] != 1. || b.iter().any(|v| !v.is_finite())) {
            return err("reviewed shutter original backing requires exact finite opaque RGB");
        }
        if let Some(b) = b {
            let x: [f32; 4] = b.try_into()?;
            if self.first_backing.is_none() {
                self.first_backing = Some(x);
            }
            if self
                .first_backing
                .is_some_and(|v| v.map(f32::to_bits) != x.map(f32::to_bits))
            {
                self.constant_unaffected = false;
            }
        }
        let n = records.len();
        stats.max_simultaneous_original_samples = stats.max_simultaneous_original_samples.max(n);
        charge(
            work,
            8 + n * (24 + 4 * (usize::BITS - (2 * n).leading_zeros()) as usize),
        )?;
        if n == 0 {
            for k in 0..4 {
                self.trans[k].weighted(f64::from(weight), 1., work)?;
                if k < 3 {
                    if let Some(b) = b {
                        self.beauty[k].product(f64::from(weight), b[k], work)?;
                    }
                }
            }
            return Ok(());
        }
        self.any_original_records = true;
        for r in records {
            if r.z == r.back {
                stats.total_original_points += 1;
            } else {
                stats.total_original_volumes += 1;
            }
        }
        for k in 0..4 {
            samples.clear();
            for r in records {
                samples.push(Sample {
                    rgba: [0., 0., 0., r.a[k]],
                    z: r.z,
                    back: r.back,
                });
            }
            let t = math::visibility_weights_and_transmission(samples, &[], work, weights)?;
            if !t.is_finite() || !(0. ..=1.).contains(&t) {
                return err("invalid original shutter phase residual");
            }
            let mut phase_abs = Sum::default();
            let mut phase_light = Sum::default();
            let mut a = [Sum::default(); MAX_PLATES];
            let mut l = [Sum::default(); MAX_PLATES];
            for (r, &w) in records.iter().zip(weights.iter()) {
                phase_abs.product(w, r.a[k], work)?;
                if k < 3 {
                    phase_light.product(w, r.rgb[k], work)?;
                }
                if named {
                    a[r.layer].product(w, r.a[k], work)?;
                    if k < 3 {
                        l[r.layer].product(w, r.rgb[k], work)?;
                    }
                }
            }
            let closure = (phase_abs.value() + t - 1.).abs();
            if closure > 1e-10 {
                return err("reviewed shutter original same-time absorption plus residual fails conservation");
            }
            stats.max_phase_f64_absorption_closure_error =
                stats.max_phase_f64_absorption_closure_error.max(closure);
            self.trans[k].weighted(f64::from(weight), t, work)?;
            add_response(&mut self.total_abs[k], &phase_abs, weight, work)?;
            if k < 3 {
                add_response(&mut self.light[k], &phase_light, weight, work)?;
                if t != 1. || phase_light.n != 0 {
                    self.constant_unaffected = false;
                }
                if let Some(b) = b {
                    // Correlated same-time transmission×backing is strictly
                    // inside this phase sum, before response weighting.
                    phase_light.product(t, b[k], work)?;
                    add_response(&mut self.beauty[k], &phase_light, weight, work)?;
                }
            }
            if named {
                for i in 0..plate_count {
                    add_response(&mut self.abs[i][k], &a[i], weight, work)?;
                    if k < 3 {
                        add_response(&mut self.rad[i][k], &l[i], weight, work)?;
                    }
                }
            }
        }
        Ok(())
    }
    fn finish(
        &self,
        den: u32,
        field: &[FieldSpec],
        named: bool,
        plates: usize,
        stats: &mut ExposureStats,
        work: &mut usize,
    ) -> Res<(Vec<f32>, [f32; 4])> {
        // Empty rays have exact zero emitted light and unit residual at
        // every time; no trans/ledger normalization can change those words.
        // A changing original backing is still correctly exposure averaged.
        if !self.any_original_records {
            let mut beauty = [0., 0., 0., 1.];
            if let Some(b) = self.first_backing {
                if self.constant_unaffected {
                    beauty = b;
                    stats.exact_constant_unaffected_backing_pixels += 1;
                } else {
                    for k in 0..3 {
                        beauty[k] = normalized(&self.beauty[k], den, work)?;
                    }
                }
            }
            return Ok((
                field
                    .iter()
                    .map(|f| {
                        if matches!(f.kind, FieldKind::Trans(_)) {
                            1.
                        } else {
                            0.
                        }
                    })
                    .collect(),
                beauty,
            ));
        }
        for k in 0..4 {
            let closure =
                ((self.total_abs[k].value() + self.trans[k].value()) / f64::from(den) - 1.).abs();
            if closure > 1e-10 {
                return err("native shutter weighted absorption plus residual fails conservation");
            }
            stats.max_integrated_f64_absorption_closure_error = stats
                .max_integrated_f64_absorption_closure_error
                .max(closure);
            let stored = f64::from(normalized(&self.trans[k], den, work)?)
                + if named {
                    let mut a = 0.;
                    for i in 0..plates {
                        a += f64::from(normalized(&self.abs[i][k], den, work)?);
                    }
                    a
                } else {
                    f64::from(normalized(&self.total_abs[k], den, work)?)
                };
            let error = (stored - 1.).abs();
            if error > 2e-7 {
                return err("native shutter stored absorption plus residual fails conservation");
            }
            stats.max_integrated_stored_absorption_closure_error = stats
                .max_integrated_stored_absorption_closure_error
                .max(error);
        }
        let mut vals = Vec::with_capacity(field.len());
        for f in field {
            let s = match f.kind {
                FieldKind::Rad(i, k) => &self.rad[i][k],
                FieldKind::Abs(i, k) => &self.abs[i][k],
                FieldKind::Light(k) => &self.light[k],
                FieldKind::Trans(k) => &self.trans[k],
            };
            let v = normalized(s, den, work)?;
            if matches!(f.kind, FieldKind::Abs(..) | FieldKind::Trans(_))
                && !(0. ..=1.).contains(&v)
            {
                return err("native shutter exposure coverage outside unit interval");
            }
            vals.push(v);
        }
        let mut beauty = [0., 0., 0., 1.];
        if let Some(b) = self.first_backing {
            if self.constant_unaffected {
                beauty = b;
                stats.exact_constant_unaffected_backing_pixels += 1;
            } else {
                for k in 0..3 {
                    beauty[k] = normalized(&self.beauty[k], den, work)?;
                }
            }
        }
        Ok((vals, beauty))
    }
}

struct PhaseInput {
    snapshot_dir: PathBuf,
    snapshots: FrameSnapshots,
    readers: Vec<Reviewed>,
    backing: Option<crate::effects::Frame>,
}
fn insert_clock(a: &mut Attrs, frame: i64, s: SequencePackageSpec) -> Res<()> {
    for (key, v) in [
        (b"kimoPlateFrame".as_slice(), frame),
        (b"kimoPlateRateNum", s.rate_num),
        (b"kimoPlateRateDen", s.rate_den),
    ] {
        a.insert(
            key.to_vec(),
            (b"int".to_vec(), i32::try_from(v)?.to_le_bytes().to_vec()),
        );
    }
    Ok(())
}
fn phase_physical(r: &RawReader) -> Res<()> {
    if !r.source.explicit_chromaticities
        || [
            b"kimoDeepChromatic".as_slice(),
            b"kimoAlphaMode",
            b"kimoPlateFrame",
            b"kimoPlateRateNum",
            b"kimoPlateRateDen",
            b"framesPerSecond",
        ]
        .iter()
        .any(|k| !r.attrs.contains_key(*k))
    {
        return err("reviewed shutter requires original physically declared color, component association and exact source frame/rate tags");
    }
    if r.attrs.contains_key(b"multiView".as_slice())
        || r.attrs
            .get(b"deepImageState".as_slice())
            .is_some_and(|(t, v)| t != b"deepImageState" || v.len() != 1 || v[0] > 3)
    {
        return err("unsupported original shutter deep view or deep image state");
    }
    Ok(())
}
pub(super) fn run(a: &Value) -> Res<Value> {
    let mut q: ShutterShot = serde_json::from_value(a.clone())?;
    let (den, finishing) = q.admit()?;
    let spec = q.spec();
    let limits = crate::resource_limits::current();
    let available = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64)
        .checked_sub(FIXED)
        .filter(|v| *v > 0)
        .ok_or("insufficient reviewed shutter memory")?;
    crate::resource_limits::reserve(FIXED as usize)?;
    let stage = Stage::new(&q.output_dir)?;
    let mut beauty = if finishing {
        Some(OutputSequence::new(&stage.dir.join("beauty"), spec)?)
    } else {
        None
    };
    let mut unique = BTreeSet::new();
    let mut pins = Vec::new();
    let mut reg = None::<Layout>;
    let mut maps = vec![None::<Option<String>>; q.plates.len()];
    let mut source_bytes = MAX_BYTES;
    let mut decoded = MAX_BYTES;
    let mut sample_budget = limits.max_samples.min(MAX_SAMPLES);
    let mut work = MAX_WORK;
    let mut output_bytes = TOTAL_OUTPUT;
    let fields = fields(&q);
    let channels = fields.iter().map(|f| f.channel.clone()).collect::<Vec<_>>();
    let beauty_channels = ["A", "B", "G", "R"]
        .into_iter()
        .map(|n| FlatAovChannel {
            name: n.into(),
            p_linear: n == "A",
        })
        .collect::<Vec<_>>();
    let mut frame_rows = Vec::new();
    let mut reports = Vec::new();
    let mut files = Vec::new();
    for job in &q.frames {
        crate::guard::check();
        let mut inputs = Vec::<PhaseInput>::new();
        let mut retained = 0u64;
        let mut back_bytes = 0u64;
        for phase in &job.phases {
            crate::guard::check();
            let snapshot_dir = stage.dir.join(format!("phase-{:02}", phase.bin));
            std::fs::create_dir(&snapshot_dir)?;
            let mut snapshots = FrameSnapshots::new();
            let mut readers = Vec::<Reviewed>::new();
            for (i, l) in q.plates.iter().enumerate() {
                let src = phase
                    .sources
                    .iter()
                    .find(|s| s.plate == l.name)
                    .ok_or("missing original shutter phase plate")?;
                let shared =
                    snapshots.get_in(src, &snapshot_dir, &mut unique, &mut source_bytes)?;
                let snapshot_path = shared.snapshot.path.clone();
                let shared_file = shared.shared;
                let free = available
                    .checked_sub(retained)
                    .and_then(|v| v.checked_sub(back_bytes))
                    .filter(|v| *v > 0)
                    .ok_or("reviewed shutter aggregate retained reader/backing memory bound")?;
                let mut adm = limits;
                adm.memory_bytes = free;
                let restore = crate::resource_limits::install(adm);
                let reader = Reader::open_impl(
                    &snapshot_path,
                    src.source_part_index,
                    false,
                    None,
                    limits.max_pixels,
                    usize::try_from(sample_budget)?,
                    (free / 256).min(524288) as usize,
                    (free / 192).min(4194304) as usize,
                    (free / 4).min(128 << 20) as usize,
                    true,
                )?;
                drop(restore);
                let reader = RawReader::new(reader, None)?;
                verify_part_identity(&reader, src, shared_file)?;
                phase_physical(&reader)?;
                let view = q.view(l);
                attrs(&reader, &view, phase.source_frame, true)?;
                let layout = &reader.source.lay;
                if reg.as_ref().is_some_and(|r| r != layout) {
                    return err("reviewed shutter registration or original scene-linear color differs across source phases or plates");
                }
                if reg.is_none() {
                    reg = Some(layout.clone());
                }
                let n = reader.source.declared_samples();
                sample_budget = sample_budget
                    .checked_sub(n)
                    .ok_or("reviewed shutter aggregate original sample bound")?;
                decoded = decoded
                    .checked_sub(reader.source.declared_bytes())
                    .ok_or("reviewed shutter aggregate original decoded-byte bound")?;
                retained = retained
                    .checked_add(reader.source.retained_chunks_bytes() as u64)
                    .filter(|n| *n <= available)
                    .ok_or("reviewed shutter retained reader memory bound")?;
                if retained
                    .checked_add(back_bytes)
                    .is_none_or(|v| v > available)
                {
                    return err("reviewed shutter aggregate retained source/backing memory");
                }
                crate::resource_limits::reserve(usize::try_from(FIXED + retained + back_bytes)?)?;
                let route = Route::new(&reader, &view, l, &[], i)?;
                let semantic = route.map.as_ref().map(|m| m.semantic_sha256.clone());
                if maps[i].as_ref().is_some_and(|m| m != &semantic) {
                    return err("reviewed shutter original plate native IDManifest semantics changed across phases");
                }
                maps[i] = Some(semantic.clone());
                let audit = RawAudit::new(&reader.output_channels);
                let report = json!({"source":src,"declared_original_samples":n,"source_actual_part_index":reader.source.part_index,"source_actual_part_name":reader.source.part_name,
                    "native_id_manifest_semantic_sha256":semantic,"original_compressed_id_manifest_sha256":reader.attrs.get(b"idManifest".as_slice()).map(|(_,b)|sha256_hex(b))});
                readers.push(Reviewed {
                    reader,
                    route,
                    audit,
                    report,
                });
            }
            let layout = reg
                .as_ref()
                .ok_or("missing original shutter phase registration")?;
            let backing = if let Some(b) = &phase.opaque_background {
                let can = canonical_regular(&b.path)?;
                if !unique.insert(can) {
                    return err("reviewed shutter reuses canonical original backing across time or other original inputs");
                }
                let free = available
                    .checked_sub(retained)
                    .and_then(|v| v.checked_sub(back_bytes))
                    .filter(|v| *v > 0)
                    .ok_or("reviewed shutter remaining original backing memory bound")?;
                let pic = grade::background_checked(
                    b,
                    layout,
                    q.source_spec(phase.source_frame),
                    phase.source_frame,
                    &snapshot_dir.join("reviewed-background.exr"),
                    free,
                    &mut source_bytes,
                    &mut pins,
                    true,
                )?;
                back_bytes = back_bytes
                    .checked_add((pic.d.len() as u64) * 4)
                    .ok_or("reviewed shutter aggregate backing memory overflow")?;
                if retained
                    .checked_add(back_bytes)
                    .is_none_or(|v| v > available)
                {
                    return err("reviewed shutter retained original backing memory exceeded");
                }
                Some(pic)
            } else {
                None
            };
            inputs.push(PhaseInput {
                snapshot_dir,
                snapshots,
                readers,
                backing,
            });
        }
        let layout = reg
            .as_ref()
            .ok_or("missing reviewed shutter original registration")?;
        let mut aov_meta = layout.meta.clone();
        insert_clock(&mut aov_meta, job.frame, spec)?;
        aov_meta.insert(
            SHUTTER_TAG.to_vec(),
            (b"string".to_vec(), MODEL.as_bytes().to_vec()),
        );
        let mut beauty_meta = layout.meta.clone();
        insert_clock(&mut beauty_meta, job.frame, spec)?;
        beauty_meta.insert(
            b"kimoAlphaMode".to_vec(),
            (b"string".to_vec(), b"straight".to_vec()),
        );
        let path = stage.dir.join(format!("frame_{:08}.exr", job.frame));
        let mut writer = FlatAovWriter::create(
            path.to_str().ok_or("invalid native shutter utility path")?,
            layout,
            &channels,
            aov_meta.clone(),
        )?;
        let mut bw = beauty
            .as_ref()
            .map(|b| -> Res<_> {
                let p = b.frame_path(job.frame)?;
                FlatAovWriter::create(
                    p.to_str()
                        .ok_or("invalid native shutter ordinary beauty path")?,
                    layout,
                    &beauty_channels,
                    beauty_meta.clone(),
                )
            })
            .transpose()?;
        let mut stats = ExposureStats::default();
        let mut h = Sha256::new();
        let mut bh = Sha256::new();
        let mut records = Vec::new();
        let mut samples = Vec::new();
        let mut weights = Vec::new();
        for y in 0..layout.h {
            crate::guard::check();
            let initial = retained
                .checked_add(back_bytes)
                .and_then(|n| n.checked_add(writer.retained()))
                .and_then(|n| n.checked_add(bw.as_ref().map_or(0, FlatAovWriter::retained)))
                .and_then(|n| n.checked_add(8 << 20))
                .and_then(|n| n.checked_add((layout.w as u64) * (channels.len() as u64 + 4) * 8))
                .ok_or("native shutter aggregate row memory overflow")?;
            let plan = inputs
                .iter()
                .flat_map(|p| p.readers.iter())
                .try_fold(initial, |n, r| {
                    n.checked_add(r.reader.plan(y))
                        .ok_or("native shutter aggregate row memory overflow")
                })?;
            if plan > available {
                return err(
                    "native shutter aggregate original same-time reader/backing/row memory limit",
                );
            }
            crate::resource_limits::reserve(usize::try_from(FIXED + plan)?)?;
            let mut rows = Vec::<Vec<RawRow>>::with_capacity(inputs.len());
            for phase in &mut inputs {
                let mut phase_rows = Vec::with_capacity(phase.readers.len());
                for r in &mut phase.readers {
                    let row = r.reader.row(y)?;
                    if let Some(ids) = r.route.ids {
                        ids.validate_row(&row)?;
                    }
                    r.audit.row(&row)?;
                    phase_rows.push(row);
                }
                rows.push(phase_rows);
            }
            let mut planes = vec![vec![0.; layout.w]; fields.len()];
            let mut bp = vec![vec![0.; layout.w]; 4];
            for x in 0..layout.w {
                if x % 128 == 0 {
                    crate::guard::check();
                }
                let mut acc = Acc::default();
                for (i, (phase, phase_rows)) in inputs.iter().zip(&rows).enumerate() {
                    records.clear();
                    for (j, row) in phase_rows.iter().enumerate() {
                        let (lo, hi) = row.from_to(x, 1);
                        if records.len() + hi - lo > PER_PIXEL {
                            return err("native shutter aggregate same-time original sample-per-pixel bound");
                        }
                        let reader = &phase.readers[j];
                        for k in lo..hi {
                            records.push(reader.route.record(
                                &reader.reader.output_channels,
                                row,
                                k,
                                q.plates[j].role,
                            )?);
                        }
                    }
                    let backing = phase.backing.as_ref().map(|p| {
                        let at = (y * layout.w + x) * 4;
                        &p.d[at..at + 4]
                    });
                    acc.phase(
                        &records,
                        q.plates.len(),
                        q.exposure_response_weights[i],
                        q.named_plate_ledgers,
                        backing,
                        &mut work,
                        &mut stats,
                        &mut samples,
                        &mut weights,
                    )?;
                }
                let (vals, rgba) = acc.finish(
                    den,
                    &fields,
                    q.named_plate_ledgers,
                    q.plates.len(),
                    &mut stats,
                    &mut work,
                )?;
                for (v, p) in vals.into_iter().zip(&mut planes) {
                    p[x] = v;
                }
                if bw.is_some() {
                    for v in rgba {
                        bh.update(&v.to_le_bytes());
                    }
                    for (j, v) in [rgba[3], rgba[2], rgba[1], rgba[0]].into_iter().enumerate() {
                        bp[j][x] = v;
                    }
                }
            }
            hash_row(&mut h, &planes);
            writer.row(&planes)?;
            if let Some(b) = bw.as_mut() {
                b.row(&bp)?;
            }
        }
        let mut phase_reports = Vec::new();
        let mut total = 0u64;
        for (i, input) in inputs.into_iter().enumerate() {
            let phase = &job.phases[i];
            let mut sources = Vec::new();
            let mut phase_samples = 0u64;
            for r in input.readers {
                let Reviewed {
                    reader,
                    route: _,
                    audit,
                    mut report,
                } = r;
                let n = reader.source.declared_samples();
                if audit.samples != n || reader.source.samples as u64 != n {
                    return err("native shutter failed to audit every original sample of a phase");
                }
                phase_samples += n;
                reader.source.unchanged()?;
                report["consumed_original_raw"] = audit.finish(&reader.output_channels);
                sources.push(report);
                drop(reader);
            }
            drop(input.backing);
            let (unique_count, shared_count) = input.snapshots.finish(&mut pins)?;
            std::fs::remove_dir(input.snapshot_dir)?;
            total += phase_samples;
            phase_reports.push(json!({"bin":phase.bin,"source_frame":phase.source_frame,"response_weight":q.exposure_response_weights[i],
                "original_samples":phase_samples,"sources":sources,"opaque_background":phase.opaque_background,"unique_reviewed_deep_file_snapshots":unique_count,"shared_multipart_file_snapshots":shared_count}));
        }
        if stats.total_original_points + stats.total_original_volumes != total {
            return err(
                "native shutter same-time optical sample count differs from audited originals",
            );
        }
        writer.finish()?;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)?
            .sync_all()?;
        let (stamp, sha) = digest_file(&path, None)?;
        let words = h.finish_hex();
        output_bytes = output_bytes
            .checked_sub(stamp.len())
            .ok_or("native shutter aggregate utility output limit")?;
        verify_aov(&path, layout, &channels, &aov_meta, &words)?;
        let (after, hash) = digest_file(&path, Some(stamp.len()))?;
        if !same_stamp(&stamp, &after) || hash != sha {
            return err("reviewed shutter utility changed after native reopen");
        }
        let file = path
            .file_name()
            .and_then(|p| p.to_str())
            .ok_or("invalid native shutter utility filename")?;
        frame_rows.push(json!({"frame":job.frame,"file":file,"bytes":stamp.len(),"sha256":sha}));
        let mut rep = json!({"frame":job.frame,"phases":phase_reports,"stats":stats,"native_float_scanline_planes_f32le_sha256":words});
        if let Some(b) = bw {
            b.finish()?;
            rep["ordinary_beauty"] = serde_json::to_value(
                beauty
                    .as_mut()
                    .ok_or("missing shutter ordinary beauty sequence")?
                    .record_frame(job.frame, Some(&bh.finish_hex()))?,
            )?;
        }
        reports.push(rep);
        files.push((path, stamp.len(), sha));
    }
    let finished=beauty.map(|b|b.finish(json!({"model":MODEL,"profile":"ordinary_opaque_scene_linear_shutter_exposure_from_independent_original_same_time_deep_solve_and_phase_backing","parent_manifest":"../manifest.json"}))).transpose()?;
    let beauty_manifest = if let Some(b) = finished {
        let dir = stage.dir.join("beauty");
        for r in b.frames {
            output_bytes = output_bytes
                .checked_sub(r.bytes)
                .ok_or("native shutter aggregate beauty output limit")?;
            files.push((dir.join(r.file), r.bytes, r.sha256));
        }
        for (name, sha) in [
            ("manifest.json", b.manifest_sha256.clone()),
            ("provenance.json", b.provenance_sha256.clone()),
        ] {
            let p = dir.join(name);
            let (stamp, h) = digest_file(&p, None)?;
            if h != sha {
                return err("reviewed shutter nested ordinary beauty manifest changed");
            }
            files.push((p, stamp.len(), sha));
        }
        Some(
            json!({"directory":"beauty","manifest_sha256":b.manifest_sha256,"provenance_sha256":b.provenance_sha256}),
        )
    } else {
        None
    };
    let m = json!({"schema":SCHEMA,"width":q.width,"height":q.height,"first_frame":q.first_frame,"rate":{"num":q.rate.num,"den":q.rate.den},
        "source_first_frame":q.source_first_frame,"source_rate":{"num":q.source_rate.num,"den":q.source_rate.den},"source_bins_per_frame":q.source_bins_per_frame,
        "shutter_open_bin":q.shutter_open_bin,"shutter_close_bin":q.shutter_close_bin,"exposure_response_weights":q.exposure_response_weights,"exposure_response_sum":den,
        "phase_model":q.phase_model,"gamut":q.gamut,"reference_white_nits":q.reference_white_nits,"plates":q.plates,"named_plate_ledgers":q.named_plate_ledgers,
        "frames":frame_rows,"beauty":beauty_manifest,"storage":"float32","profile":"time_integrated_original_chromatic_radiance_and_residual_not_deep_geometry_or_over"});
    let p = json!({"model":MODEL,"scope":"one independently solved original simultaneous optical ray per reviewed held exposure bin; exact integer-response weighted unrounded original optical terms, one final rational FLOAT rounding; no temporal interpolation or overlap of depths across phase",
        "moving_backing_policy":"sum each original phase visible radiance plus its own component residual times its own reviewed opaque backing before exposure normalization; no mean-transmission times mean-backing shortcut",
        "utility_policy":"exposure.L is additive time-integrated visible emitted radiance, exposure.T independent source RGB/general-A residual expectation; named rad/abs are exposure-integrated original plate ledgers only, not layers or geometry",
        "source_clock_policy":"explicit original high-rate source frame marks and exact standard rational source rate, grid anchor and aligned whole bins; exact for the reviewed held-bin representatives, not reconstruction of unknown continuous motion or sensor exposure",
        "source_snapshot_and_final_rehash_verified":true,"aggregate_original_samples":limits.max_samples.min(MAX_SAMPLES)-sample_budget,"aggregate_unique_encoded_source_bytes":MAX_BYTES-source_bytes,
        "aggregate_decoded_original_deep_bytes":MAX_BYTES-decoded,"aggregate_work":MAX_WORK-work,"frames":reports});
    for (name, v) in [("manifest.json", &m), ("provenance.json", &p)] {
        let path = stage.dir.join(name);
        let (n, h) = json_file(&path, v)?;
        files.push((path, n, h));
    }
    let expected_top = q.frames.len() + 2 + usize::from(beauty_manifest.is_some());
    if std::fs::read_dir(&stage.dir)?.count() != expected_top {
        return err("unexpected native shutter package stage member");
    }
    for (path, n, h) in &files {
        crate::guard::check();
        if digest_file(path, Some(*n))?.1 != *h {
            return err("reviewed native shutter packaged member changed before publication");
        }
    }
    publish::sync_dir(&stage.dir)?;
    verify_originals(&pins)?;
    let dest = stage.dest.clone();
    let synced = stage.commit()?;
    Ok(
        json!({"package":{"directory":dest,"manifest_sha256":files[files.len()-2].2,"provenance_sha256":files[files.len()-1].2,"parent_directory_synced":synced,"manifest":m},"proof":p}),
    )
}

#[cfg(test)]
mod rounding_tests {
    use super::*;
    #[test]
    fn exact_shutter_integer_rational_normalization_midpoints_hdr_and_overflow() {
        let mut work = MAX_WORK;
        let mut s = Sum::default();
        s.weighted(1., 2f64.powi(75), &mut work).unwrap();
        s.weighted(1., 1., &mut work).unwrap();
        s.weighted(-1., 2f64.powi(75), &mut work).unwrap();
        assert_eq!(
            normalized(&s, 3, &mut work).unwrap().to_bits(),
            (1f32 / 3.).to_bits()
        );
        let mut tie = Sum::default();
        tie.weighted(3., 1., &mut work).unwrap();
        tie.weighted(3., 2f64.powi(-24), &mut work).unwrap();
        assert_eq!(
            normalized(&tie, 3, &mut work).unwrap().to_bits(),
            1f32.to_bits()
        );
        tie.weighted(1., 2f64.powi(-60), &mut work).unwrap();
        assert_eq!(
            normalized(&tie, 3, &mut work).unwrap().to_bits(),
            1f32.to_bits() + 1
        );
        let mut sub = Sum::default();
        sub.product(1., f32::from_bits(1), &mut work).unwrap();
        assert_eq!(normalized(&sub, 2, &mut work).unwrap().to_bits(), 0);
        let mut over = Sum::default();
        over.weighted(3., OVERFLOW_MIDPOINT, &mut work).unwrap();
        assert!(normalized(&over, 3, &mut work)
            .unwrap_err()
            .to_string()
            .contains("finite FLOAT storage"));
    }
}
