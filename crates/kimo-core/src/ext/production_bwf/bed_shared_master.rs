//! Complete measured common-gain mastering for localized native beds.
//! One gain per explicitly named speaker layout, shared by M&E and every
//! language version. The actual reopened PCM24 programme determines
//! acceptance; no hidden limiter, individual normalization or clipping.
use super::*;
use kimo_fc_audio::biquad::{Biquad, Coeffs};

const PCM: Encoding = Encoding::Pcm24;
const STEP: u64 = 4800;
const MIN_FRAMES: u64 = 3 * RATE;
const MAX_FRAMES: u64 = 1800 * RATE;
// ITU-R BS.1770-5 Annex 1 and Annex 3 Table 4/5. Fixed 48k.
// WAVE 7.1 order FL FR FC LFE BL BR SL SR: nominal back +/-135
// unweighted, side +/-90 weighted; not a historical all-back FFmpeg map.
const WEIGHTS: [[f64; 8]; 3] = [
    [1., 1., 0., 0., 0., 0., 0., 0.],
    [1., 1., 1., 0., 1.41, 1.41, 0., 0.],
    [1., 1., 1., 0., 1., 1., 1.41, 1.41],
];
const PREF: Coeffs = Coeffs {
    b0: 1.53512485958697,
    b1: -2.69169618940638,
    b2: 1.19839281085285,
    a1: -1.69065929318241,
    a2: 0.73248077421585,
};
const RLB: Coeffs = Coeffs {
    b0: 1.,
    b1: -2.,
    b2: 1.,
    a1: -1.99004745483398,
    a2: 0.99007225036621,
};
fn lufs(energy: f64) -> f64 {
    -0.691 + 10. * energy.log10()
}
fn absolute() -> f64 {
    10f64.powf((-70. + 0.691) / 10.)
}
fn db_gain(db: f64) -> f64 {
    10f64.powf(db / 20.)
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct Delivery {
    layout: String,
    target_lufs: f64,
    tolerance_lu: f64,
    max_true_peak_dbtp: f64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MasterRequest {
    directory: String,
    expected_manifest_sha256: String,
    dest_dir: String,
    deliveries: Vec<Delivery>,
    #[serde(default = "min_gain")]
    min_gain_db: f64,
    #[serde(default = "max_gain")]
    max_gain_db: f64,
    #[serde(default)]
    container: Container,
    #[serde(default = "default_mib")]
    max_output_mib: u64,
}
fn min_gain() -> f64 {
    -48.
}
fn max_gain() -> f64 {
    12.
}
fn rules(req: &MasterRequest) -> Result<Vec<&Delivery>, String> {
    if req.deliveries.len() != 3
        || !(-96.0..=24.0).contains(&req.min_gain_db)
        || !(-96.0..=24.0).contains(&req.max_gain_db)
        || req.min_gain_db > req.max_gain_db
        || !(16..=MAX_OUTPUT_MIB).contains(&req.max_output_mib)
    {
        return Err("shared mastering requires three layout rules, ordered finite gain bounds [-96,24] and max_output_mib 16..32768".into());
    }
    let mut out = Vec::new();
    for (layout, _, _) in LAYOUTS {
        let v: Vec<_> = req
            .deliveries
            .iter()
            .filter(|r| r.layout == layout)
            .collect();
        if v.len() != 1
            || !(-40.0..=-8.0).contains(&v[0].target_lufs)
            || !(0.05..=3.0).contains(&v[0].tolerance_lu)
            || !(-24.0..=0.0).contains(&v[0].max_true_peak_dbtp)
        {
            return Err("each distinct layout needs valid target LUFS [-40,-8], tolerance [0.05,3] and true-peak ceiling [-24,0]".into());
        }
        out.push(v[0]);
    }
    Ok(out)
}
#[derive(Deserialize, Serialize, PartialEq, Eq, Clone)]
struct Basis {
    layout: String,
    data_sha256: String,
}
#[derive(Deserialize)]
struct Version {
    role: String,
    directory: String,
    me_payloads: Option<Vec<Basis>>,
    outputs: Vec<Value>,
}
#[derive(Deserialize)]
struct Localization {
    schema: String,
    encoding: Encoding,
    sample_rate: u64,
    clock: Clock,
    container: String,
    versions: Vec<Version>,
    shared_me_verified: bool,
    source_project_replayed: bool,
    dialogue_separation_inferred: bool,
    loudness_certified: bool,
}
struct Role {
    role: String,
    root: PathBuf,
    members: Vec<Member>,
}
struct Source {
    root: PathBuf,
    clock: Clock,
    rf64: bool,
    bytes: u64,
    sha: String,
    roles: Vec<Role>,
}
fn source(req: &MasterRequest, dst: &Path) -> Result<Source, String> {
    if !digest(&req.expected_manifest_sha256) {
        return Err(
            "shared mastering requires complete reviewed lowercase localization manifest SHA256"
                .into(),
        );
    }
    let root = directory(&req.directory)?;
    if dst.starts_with(&root) || root.starts_with(dst) {
        return Err("shared mastering destination overlaps reviewed localization input".into());
    }
    let path = root.join("manifest.json");
    let stat = stamp(&fs::symlink_metadata(&path).map_err(io)?)?;
    let raw = read_metadata(&path, stat.0 as usize)?;
    if sha256_hex(&raw) != req.expected_manifest_sha256 {
        return Err("shared mastering localization manifest SHA256 mismatch".into());
    }
    let m: Localization = serde_json::from_slice(&raw)
        .map_err(|e| format!("invalid reviewed native localization manifest: {e}"))?;
    let rf64 = match m.container.as_str() {
        "RIFF" => false,
        "RF64" => true,
        _ => return Err("shared mastering requires native RIFF or RF64 localization".into()),
    };
    let t = m.clock;
    if m.schema != "kimo.native-production-bed-localization.1"
        || m.encoding != ENC
        || m.sample_rate != RATE
        || !m.shared_me_verified
        || m.source_project_replayed
        || m.dialogue_separation_inferred
        || m.loudness_certified
        || !(MIN_FRAMES..=MAX_FRAMES).contains(&t.sample_frames)
        || t.record_start_sample.checked_add(t.sample_frames) != Some(t.record_end_exclusive)
        || t.record_zero_bwf_time_reference
            .checked_add(t.record_start_sample)
            != Some(t.bwf_time_reference)
        || t.bwf_time_reference
            .checked_add(t.sample_frames)
            .is_none_or(|end| end > DAY)
        || !(2..=3).contains(&m.versions.len())
    {
        return Err("shared mastering requires native FLOAT32 reviewed localization v1, 3..1800-second exact programme and valid BWF clock".into());
    }
    let mut roles = Vec::new();
    let mut basis = Vec::<Basis>::new();
    for (j, v) in m.versions.into_iter().enumerate() {
        let name = ["me", "original", "dub"][j];
        if v.role != name
            || v.directory != name
            || v.outputs.len() != 3
            || (if j == 0 {
                v.me_payloads.is_some()
            } else {
                v.me_payloads.as_deref() != Some(basis.as_slice())
            })
        {
            return Err("reviewed localization has contradictory role order or exact shared M&E digest binding".into());
        }
        let folder = root.join(name);
        let canonical = directory(
            folder
                .to_str()
                .ok_or("localization role path not Unicode")?,
        )?;
        if canonical != folder {
            return Err("reviewed localization role directory must remain canonical".into());
        }
        let mut members = Vec::new();
        for (idx, row) in v.outputs.into_iter().enumerate() {
            let (layout, names, mask) = LAYOUTS[idx];
            let member: Member = serde_json::from_value(row.clone())
                .map_err(|e| format!("invalid localization master member: {e}"))?;
            let data = data_size(t.sample_frames, names.len(), ENC)?;
            if member.layout != layout
                || member.file != format!("{layout}.wav")
                || member.data_bytes != data
                || member.file_bytes != data + head_len(ENC, rf64)
                || row["container"] != json!(m.container)
                || row["encoding"] != "float32"
                || row["channel_mask"] != json!(mask)
                || row["sample_rate"] != json!(RATE)
                || row["sample_frames"] != json!(t.sample_frames)
                || row["bwf_time_reference"] != json!(t.bwf_time_reference)
                || !row["speakers"].as_array().is_some_and(|a| {
                    a.len() == names.len()
                        && a.iter()
                            .zip(names)
                            .all(|(v, n)| v["speaker"].as_str() == Some(*n))
                })
                || !digest(&member.file_sha256)
                || !digest(&member.header_sha256)
                || !digest(&member.data_sha256)
            {
                return Err("reviewed localization member contradicts FLOAT32 layout, clock, extent or identity".into());
            }
            if j == 0 {
                basis.push(Basis {
                    layout: layout.into(),
                    data_sha256: member.data_sha256.clone(),
                });
            }
            members.push(member);
        }
        roles.push(Role {
            role: name.into(),
            root: canonical,
            members,
        });
    }
    if t.sample_frames
        .checked_mul(WIDTH as u64 * roles.len() as u64)
        .is_none_or(|v| v > crate::guard::effective_limits().max_samples)
    {
        return Err("shared mastering exceeds active aggregate output sample budget".into());
    }
    Ok(Source {
        root,
        clock: t,
        rf64,
        bytes: stat.0,
        sha: req.expected_manifest_sha256.clone(),
        roles,
    })
}

#[derive(Clone, Serialize)]
struct Gated {
    integrated_lufs: Option<f64>,
    relative_gate_lufs: Option<f64>,
    absolute_gated_blocks: usize,
    relative_gated_blocks: usize,
}
fn gated(blocks: &[f64], gain_db: f64) -> Gated {
    let power = 10f64.powf(gain_db / 10.);
    let a = absolute();
    let (sum, n) = blocks
        .iter()
        .map(|v| v * power)
        .filter(|v| *v > a)
        .fold((0., 0usize), |(s, n), v| (s + v, n + 1));
    let threshold = (n > 0).then(|| sum / n as f64 / 10.);
    let (sum2, n2) = threshold.map_or((0., 0usize), |t| {
        blocks
            .iter()
            .map(|v| v * power)
            .filter(|v| *v > a && *v > t)
            .fold((0., 0usize), |(s, n), v| (s + v, n + 1))
    });
    Gated {
        integrated_lufs: (n2 > 0).then(|| lufs(sum2 / n2 as f64)),
        relative_gate_lufs: threshold.map(lufs),
        absolute_gated_blocks: n,
        relative_gated_blocks: n2,
    }
}
struct Peak {
    hist: [[f64; 24]; 8],
    pos: usize,
    sample: [f64; 8],
    recon: [f64; 8],
}
impl Default for Peak {
    fn default() -> Self {
        Self {
            hist: [[0.; 24]; 8],
            pos: 0,
            sample: [0.; 8],
            recon: [0.; 8],
        }
    }
}
impl Peak {
    fn push(&mut self, x: &[f64; 8], nc: usize) {
        self.pos = (self.pos + 11) % 12;
        for (i, v) in x[..nc].iter().enumerate() {
            self.sample[i] = self.sample[i].max(v.abs());
            let h = &mut self.hist[i];
            h[self.pos] = *v;
            h[self.pos + 12] = *v;
            let mut p = v.abs();
            for phase in PHASE {
                let r = h[self.pos..self.pos + 12]
                    .iter()
                    .zip(phase)
                    .map(|(v, k)| *v * k as f64)
                    .sum::<f64>()
                    / 8192.;
                p = p.max(r.abs());
            }
            self.recon[i] = self.recon[i].max(p);
        }
    }
    fn sample_max(&self) -> f64 {
        self.sample.into_iter().fold(0., f64::max)
    }
    fn peak_max(&self) -> f64 {
        self.recon.into_iter().fold(0., f64::max)
    }
}
struct ProgramMeter {
    frames: u64,
    expected: u64,
    nc: usize,
    weights: [f64; 8],
    filters: [(Biquad, Biquad); 8],
    sub: f64,
    sub_pos: u64,
    ring: [f64; 4],
    ring_pos: usize,
    seen: u64,
    blocks: Vec<f64>,
    peak: Peak,
}
impl ProgramMeter {
    fn new(frames: u64, idx: usize) -> Result<Self, String> {
        let n = usize::try_from((frames / STEP).saturating_sub(3))
            .map_err(|_| "shared mastering block budget overflow")?;
        crate::audio::reserve_audio(n * size_of::<f64>()).map_err(|e| e.to_string())?;
        let mut blocks = Vec::new();
        blocks.try_reserve_exact(n).map_err(|e| e.to_string())?;
        Ok(Self {
            frames: 0,
            expected: frames,
            nc: LAYOUTS[idx].1.len(),
            weights: WEIGHTS[idx],
            filters: [(Biquad::new(), Biquad::new()); 8],
            sub: 0.,
            sub_pos: 0,
            ring: [0.; 4],
            ring_pos: 0,
            seen: 0,
            blocks,
            peak: Peak::default(),
        })
    }
    fn push(&mut self, x: [f64; 8]) -> Result<(), String> {
        if self.frames >= self.expected || x[..self.nc].iter().any(|v| !v.is_finite()) {
            return Err("shared mastering excess/nonfinite programme sample".into());
        }
        if self.frames % 4096 == 0 {
            crate::guard::check();
        }
        self.peak.push(&x, self.nc);
        let mut e = 0.;
        for (i, s) in x[..self.nc].iter().enumerate() {
            if self.weights[i] == 0. {
                continue;
            } // LFE only in peak meter
            let (pre, rlb) = &mut self.filters[i];
            let v = rlb.tick(&RLB, pre.tick(&PREF, *s));
            e += v * v * self.weights[i];
        }
        if !e.is_finite() {
            return Err("shared mastering nonfinite K-weight energy".into());
        }
        self.sub += e;
        self.frames += 1;
        self.sub_pos += 1;
        if self.sub_pos == STEP {
            self.ring[self.ring_pos] = self.sub;
            self.ring_pos = (self.ring_pos + 1) % 4;
            self.sub = 0.;
            self.sub_pos = 0;
            self.seen += 1;
            if self.seen >= 4 {
                let e = (0..4)
                    .map(|j| self.ring[(self.ring_pos + 3 - j) % 4])
                    .sum::<f64>()
                    / (4 * STEP) as f64;
                self.blocks.push(e);
            }
        }
        Ok(())
    }
    fn finish(mut self) -> Result<Measured, String> {
        if self.frames != self.expected {
            return Err("shared mastering actual frame extent differs".into());
        }
        for _ in 0..11 {
            self.peak.push(&[0.; 8], self.nc);
        }
        Ok(Measured {
            blocks: self.blocks,
            peak: self.peak,
            frames: self.frames,
        })
    }
}
struct Measured {
    blocks: Vec<f64>,
    peak: Peak,
    frames: u64,
}
impl Measured {
    fn report(&self, idx: usize) -> Value {
        let g = gated(&self.blocks, 0.);
        let (_, names, _) = LAYOUTS[idx];
        let speakers:Vec<_>=names.iter().enumerate().map(|(i,s)|json!({"speaker":s,"loudness_weight":WEIGHTS[idx][i],
            "sample_peak_linear":self.peak.sample[i],"estimated_true_peak_linear":self.peak.recon[i],"estimated_true_peak_dbtp":db(self.peak.recon[i])})).collect();
        json!({"sample_frames":self.frames,"block_count":self.blocks.len(),"integrated_lufs":g.integrated_lufs,"relative_gate_lufs":g.relative_gate_lufs,
            "absolute_gated_blocks":g.absolute_gated_blocks,"relative_gated_blocks":g.relative_gated_blocks,
            "sample_peak_linear":self.peak.sample_max(),"estimated_true_peak_linear":self.peak.peak_max(),"estimated_true_peak_dbtp":db(self.peak.peak_max()),"speakers":speakers})
    }
}
fn analyze(src: &Source, role: &Role, idx: usize) -> Result<Measured, String> {
    let mut input = Input::open(&role.root, &role.members[idx], idx, src.clock, src.rf64)?;
    let nc = LAYOUTS[idx].1.len();
    let align = nc * 4;
    let mut meter = ProgramMeter::new(src.clock.sample_frames, idx)?;
    crate::audio::reserve_audio(BLOCK_FRAMES as usize * align).map_err(|e| e.to_string())?;
    let mut buf = vec![0; BLOCK_FRAMES as usize * align];
    let mut left = src.clock.sample_frames;
    while left > 0 {
        crate::guard::check();
        let n = left.min(BLOCK_FRAMES);
        let b = &mut buf[..n as usize * align];
        input.read(b)?;
        for raw in b.chunks_exact(align) {
            meter.push(words(ENC, raw, nc).0)?;
        }
        left -= n;
    }
    input.finish()?;
    meter.finish()
}

/// The exact unquantized gain-domain regions have a strict/open left
/// endpoint when a tied block group enters the absolute gate; the upper
/// endpoint belongs to that preceding region. No target-only heuristic.
#[derive(Clone, Copy, Debug, Serialize)]
struct Interval {
    lo: f64,
    hi: f64,
    lo_open: bool,
}
fn nonempty(i: Interval) -> bool {
    i.lo < i.hi || (i.lo == i.hi && !i.lo_open)
}
fn intersection(a: Interval, b: Interval) -> Option<Interval> {
    let lo = a.lo.max(b.lo);
    let hi = a.hi.min(b.hi);
    let i = Interval {
        lo,
        hi,
        lo_open: (lo == a.lo && a.lo_open) || (lo == b.lo && b.lo_open),
    };
    nonempty(i).then_some(i)
}
fn satisfying(
    blocks: &[f64],
    target: f64,
    tol: f64,
    domain: Interval,
) -> Result<Vec<Interval>, String> {
    crate::audio::reserve_audio(blocks.len() * (size_of::<f64>() + size_of::<Interval>()))
        .map_err(|e| e.to_string())?;
    let mut b: Vec<_> = blocks
        .iter()
        .copied()
        .filter(|e| *e > 0. && lufs(*e) + domain.hi >= -70.)
        .collect();
    b.sort_unstable_by(|a, b| b.total_cmp(a));
    let mut out = Vec::new();
    let mut n = 0usize;
    let mut sum = 0.;
    let mut retained = 0usize;
    let mut retained_sum = 0.;
    while n < b.len() {
        if n % 4096 == 0 {
            crate::guard::check();
        }
        let edge = b[n];
        while n < b.len() && b[n] == edge {
            sum += b[n];
            n += 1;
        }
        let relative = sum / n as f64 / 10.;
        while retained < n && b[retained] > relative {
            retained_sum += b[retained];
            retained += 1;
        }
        if retained == 0 {
            continue;
        }
        let gate = Interval {
            lo: -70. - lufs(edge),
            hi: b.get(n).map_or(f64::INFINITY, |e| -70. - lufs(*e)),
            lo_open: true,
        };
        let base = lufs(retained_sum / retained as f64);
        let wanted = Interval {
            lo: target - tol - base,
            hi: target + tol - base,
            lo_open: false,
        };
        if let Some(i) = intersection(gate, domain).and_then(|i| intersection(i, wanted)) {
            out.push(i);
        }
        if gate.lo > domain.hi {
            break;
        }
    }
    Ok(out)
}
fn intersect_sets(a: &[Interval], b: &[Interval]) -> Vec<Interval> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < a.len() && j < b.len() {
        if let Some(r) = intersection(a[i], b[j]) {
            out.push(r);
        }
        if a[i].hi < b[j].hi {
            i += 1;
        } else if a[i].hi > b[j].hi {
            j += 1;
        } else {
            i += 1;
            j += 1;
        }
    }
    out
}
fn choose_gain(
    analyses: &[Measured],
    r: &Delivery,
    min: f64,
    max: f64,
) -> Result<(f64, Interval, usize, Vec<usize>, f64), String> {
    let peak = analyses
        .iter()
        .map(|a| a.peak.peak_max())
        .fold(0., f64::max);
    let samples = analyses
        .iter()
        .map(|a| a.peak.sample_max())
        .fold(0., f64::max);
    if analyses[1..]
        .iter()
        .any(|a| !a.blocks.iter().any(|e| *e > 0.))
    {
        return Err(format!(
            "{} programme has no non-LFE K-weighted signal",
            r.layout
        ));
    }
    let l1 = PHASE
        .iter()
        .map(|p| p.iter().map(|v| i32::from(*v).abs()).sum::<i32>() as f64 / 8192.)
        .fold(1., f64::max);
    let margin = l1 / 16777216. + 1e-12; // half PCM24 LSB times maximum FIR l1
    let linear = 10f64.powf(r.max_true_peak_dbtp / 20.) - margin;
    let mut upper = max;
    if peak > 0. {
        upper = upper.min(20. * (linear / peak).log10());
    }
    if samples > 0. {
        upper = upper.min(20. * ((8388607. / 8388608.) / samples).log10());
    }
    if !upper.is_finite() || upper < min {
        return Err(format!(
            "{} no feasible shared gain within actual all-role sample/true-peak cap",
            r.layout
        ));
    }
    let domain = Interval {
        lo: min,
        hi: upper,
        lo_open: false,
    };
    let mut shared = vec![domain];
    let mut counts = Vec::new();
    for a in &analyses[1..] {
        let intervals = satisfying(&a.blocks, r.target_lufs, r.tolerance_lu, domain)?;
        counts.push(intervals.len());
        shared = intersect_sets(&shared, &intervals);
    }
    // Maximize distance to known interval endpoints; then prefer the
    // smallest gain magnitude for a deterministic, robust shared choice.
    let chosen=shared.iter().copied().max_by(|a,b|((a.hi-a.lo).total_cmp(&(b.hi-b.lo))).then_with(||{
        let aa=(a.lo+(a.hi-a.lo)*0.5).abs();let bb=(b.lo+(b.hi-b.lo)*0.5).abs();bb.total_cmp(&aa)
    })).ok_or_else(||format!("{} no feasible shared gain satisfies all language loudness targets and all-role true-peak cap",r.layout))?;
    let gain = chosen.lo + (chosen.hi - chosen.lo) * 0.5;
    if !gain.is_finite() || chosen.lo_open && gain <= chosen.lo {
        return Err("shared mastering feasible region has no representable interior gain".into());
    }
    Ok((gain, chosen, shared.len(), counts, upper))
}
fn pcm24(x: f64) -> Result<i32, String> {
    if !(-1.0..=8388607. / 8388608.).contains(&x) {
        return Err("shared mastering PCM24 overload; no clipping or hidden limiter".into());
    }
    Ok((x * 8388608.).round() as i32)
}
struct MasterFile {
    path: PathBuf,
    member: Member,
    report: Value,
}
fn master(
    src: &Source,
    role: &Role,
    idx: usize,
    dir: &Path,
    rf64: bool,
    gain_db: f64,
    r: &Delivery,
    before: &Measured,
) -> Result<MasterFile, String> {
    let t = src.clock;
    let (layout, names, mask) = LAYOUTS[idx];
    let nc = names.len();
    let mut input = Input::open(&role.root, &role.members[idx], idx, t, src.rf64)?;
    let file = format!("{layout}.wav");
    let path = dir.join(&file);
    let h = reel_header(idx, t.sample_frames, t.bwf_time_reference, PCM, rf64)?;
    let header_sha = sha256_hex(&h);
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .map_err(io)?;
    f.write_all(&h).map_err(io)?;
    let mut full = Sha256::new();
    full.update(&h);
    let mut pcm = Sha256::new();
    crate::audio::reserve_audio(BLOCK_FRAMES as usize * nc * 7).map_err(|e| e.to_string())?;
    let mut floats = vec![0; BLOCK_FRAMES as usize * nc * 4];
    let mut integer = vec![0; BLOCK_FRAMES as usize * nc * 3];
    let scale = db_gain(gain_db);
    let mut left = t.sample_frames;
    while left > 0 {
        crate::guard::check();
        let n = left.min(BLOCK_FRAMES) as usize;
        let a = &mut floats[..n * nc * 4];
        let b = &mut integer[..n * nc * 3];
        input.read(a)?;
        for (x, y) in a.chunks_exact(4).zip(b.chunks_exact_mut(3)) {
            let word = pcm24(f32::from_le_bytes(x.try_into().unwrap()) as f64 * scale)?;
            y.copy_from_slice(&word.to_le_bytes()[..3]);
        }
        f.write_all(b).map_err(io)?;
        full.update(b);
        pcm.update(b);
        left -= n as u64;
    }
    input.finish()?;
    f.sync_all().map_err(io)?;
    drop(f);
    let want_full = full.finish_hex();
    let want_pcm = pcm.finish_hex();
    let data_bytes = t.sample_frames * nc as u64 * 3;
    let file_bytes = h.len() as u64 + data_bytes;
    let (mut f, stamp) = open_reel(&path, file_bytes)?;
    let mut actual_h = vec![0; h.len()];
    f.read_exact(&mut actual_h).map_err(io)?;
    check_header(
        &actual_h,
        idx,
        t.sample_frames,
        t.bwf_time_reference,
        PCM,
        rf64,
    )?;
    if sha256_hex(&actual_h) != header_sha {
        return Err("actual mastered PCM24 header differs".into());
    }
    let mut full = Sha256::new();
    full.update(&actual_h);
    let mut pcm = Sha256::new();
    left = t.sample_frames;
    let mut meter = ProgramMeter::new(t.sample_frames, idx)?;
    while left > 0 {
        crate::guard::check();
        let n = left.min(BLOCK_FRAMES) as usize;
        let bytes = &mut integer[..n * nc * 3];
        f.read_exact(bytes).map_err(io)?;
        full.update(bytes);
        pcm.update(bytes);
        for raw in bytes.chunks_exact(nc * 3) {
            meter.push(words(PCM, raw, nc).0)?;
        }
        left -= n as u64;
    }
    if f.read(&mut [0]).map_err(io)? != 0
        || !reel_unchanged(&f, &path, stamp)?
        || full.finish_hex() != want_full
        || pcm.finish_hex() != want_pcm
    {
        return Err("actual mastered PCM24 full/payload SHA256 or identity differs".into());
    }
    let measured = meter.finish()?;
    let g = gated(&measured.blocks, 0.);
    if db(measured.peak.peak_max()).is_some_and(|v| v > r.max_true_peak_dbtp) {
        return Err(format!(
            "{layout} {} actual reopened PCM24 estimated true peak exceeds requested ceiling",
            role.role
        ));
    }
    if role.role != "me"
        && g.integrated_lufs
            .is_none_or(|v| (v - r.target_lufs).abs() > r.tolerance_lu)
    {
        return Err(format!(
            "{layout} {} actual reopened PCM24 integrated LUFS outside shared mastering target tolerance",
            role.role
        ));
    }
    let member = Member {
        layout: layout.into(),
        file,
        file_bytes,
        data_bytes,
        file_sha256: want_full,
        header_sha256: header_sha,
        data_sha256: want_pcm,
    };
    let report = json!({"layout":layout,"file":member.file,"file_bytes":member.file_bytes,"data_bytes":member.data_bytes,
        "file_sha256":member.file_sha256,"header_sha256":member.header_sha256,"data_sha256":member.data_sha256,
        "source_data_sha256":role.members[idx].data_sha256,"encoding":"pcm24","container":if rf64{"RF64"}else{"RIFF"},
        "channel_mask":mask,"sample_rate":RATE,"sample_frames":t.sample_frames,"bwf_time_reference":t.bwf_time_reference,
        "common_gain_db":gain_db,"common_gain_linear":scale,"input":before.report(idx),"output":measured.report(idx),
        "programme_loudness_required":role.role!="me","requested_checks_passed":true});
    Ok(MasterFile {
        path,
        member,
        report,
    })
}
fn run(_s: &mut Session, a: &Value) -> Result<Value, String> {
    let req: MasterRequest = serde_json::from_value(a.clone())
        .map_err(|e| format!("invalid shared localization mastering request: {e}"))?;
    let rules = rules(&req)?;
    let dst = publish::destination(&req.dest_dir)?;
    let src = source(&req, &dst)?;
    let t = src.clock;
    let rf64 = choose_container(t.sample_frames, PCM, req.container)?;
    let file_total = t
        .sample_frames
        .checked_mul(WIDTH as u64 * 3)
        .and_then(|v| v.checked_add(3 * head_len(PCM, rf64)))
        .and_then(|v| v.checked_mul(src.roles.len() as u64))
        .ok_or("shared mastering output extent overflow")?;
    let limit = req.max_output_mib * 1024 * 1024;
    if file_total
        .checked_add(METADATA_RESERVE)
        .is_none_or(|v| v > limit)
    {
        return Err("shared mastering exceeds explicit max_output_mib bound".into());
    }
    let mut stage = Stage::new(
        dst.parent()
            .ok_or("shared mastering destination parent missing")?,
    )?;
    let mut dirs = Vec::new();
    let mut files: Vec<Vec<MasterFile>> = Vec::new();
    for role in &src.roles {
        let p = stage.0.join(&role.role);
        fs::create_dir(&p).map_err(io)?;
        dirs.push(p);
        files.push(Vec::new());
    }
    let mut decisions = Vec::new();
    for (idx, r) in rules.into_iter().enumerate() {
        crate::guard::check();
        let analyses: Vec<_> = src
            .roles
            .iter()
            .map(|role| analyze(&src, role, idx))
            .collect::<Result<_, _>>()?;
        let (gain, interval, count, per_program, cap) =
            choose_gain(&analyses, r, req.min_gain_db, req.max_gain_db)?;
        for (i, role) in src.roles.iter().enumerate() {
            files[i].push(master(
                &src,
                role,
                idx,
                &dirs[i],
                rf64,
                gain,
                r,
                &analyses[i],
            )?);
        }
        decisions.push(json!({"layout":r.layout,"target_lufs":r.target_lufs,"tolerance_lu":r.tolerance_lu,"max_true_peak_dbtp":r.max_true_peak_dbtp,
            "common_gain_db":gain,"common_gain_linear":db_gain(gain),"chosen_unquantized_interval":interval,
            "common_feasible_interval_count":count,"per_program_interval_counts":per_program,"all_role_peak_limited_upper_gain_db":cap}));
    }
    let me_basis: Vec<_> = files[0]
        .iter()
        .map(|f| Basis {
            layout: f.member.layout.clone(),
            data_sha256: f.member.data_sha256.clone(),
        })
        .collect();
    let versions:Vec<_>=src.roles.iter().zip(&files).enumerate().map(|(i,(role,files))|
        json!({"role":role.role,"directory":role.role,"shared_mastered_me_payloads":(i!=0).then_some(&me_basis),
            "outputs":files.iter().map(|f|&f.report).collect::<Vec<_>>() })).collect();
    let mut manifest = json!({"schema":"kimo.native-shared-localization-master.1","clock":t,"encoding":"pcm24","sample_rate":RATE,
        "container":if rf64{"RF64"}else{"RIFF"},"source_localization_manifest_sha256":src.sha,
        "layout_decisions":decisions,"versions":versions,"common_gain_per_layout":true,"me_programme_loudness_required":false});
    manifest.as_object_mut().unwrap().extend(json!({
        "loudness_profile":"ITU-R BS.1770-5 Annex 1/3, 48 kHz K-weighting, 400 ms windows 100 ms steps, -70 absolute/-10 relative gated energy; 7.1 BL/BR +/-135 unweighted, sides +/-90 weighted",
        "peak_profile":"ITU-R BS.1770 Annex 2 example 4x FIR plus sample peaks, full continuous stream with true trailing support",
        "gain_policy":"complete intersections of unquantized gated target intervals within conservative all-role peak cap; widest feasible interval midpoint; actual reopened integer sample checks authoritative",
        "mastered_me_policy":"same gain on actual stored M&E and each already assembled language version; PCM24 quantization not a claim of integer additive closure",
        "quantization":"signed PCM24 nearest ties away; no clipping, dither, limiter or individual program gain",
        "all_source_words_verified":true,"actual_outputs_verified":true,"loudness_certified":false,"source_project_replayed":false
    }).as_object().unwrap().clone());
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    if file_total
        .checked_add(bytes.len() as u64)
        .is_none_or(|v| v > limit)
    {
        return Err("shared mastering with manifest exceeds explicit output bound".into());
    }
    let sha = write_exact(&stage.0.join("manifest.json"), &bytes)?;
    for (dir, files) in dirs.iter().zip(&files) {
        for f in files {
            hash_reel(&f.path, f.member.file_bytes, &f.member.file_sha256)?;
        }
        publish::sync_dir(dir)?;
    }
    copy_hash(
        &stage.0.join("manifest.json"),
        None,
        &sha,
        Some(bytes.len() as u64),
    )?;
    for role in &src.roles {
        for m in &role.members {
            hash_reel(&role.root.join(&m.file), m.file_bytes, &m.file_sha256)
                .map_err(|e| format!("reviewed shared mastering source changed: {e}"))?;
        }
        if directory(role.root.to_str().ok_or("non-Unicode source role path")?)? != role.root {
            return Err("shared mastering source role directory changed".into());
        }
    }
    copy_hash(
        &src.root.join("manifest.json"),
        None,
        &src.sha,
        Some(src.bytes),
    )?;
    if directory(&req.directory)? != src.root {
        return Err("shared mastering source directory changed".into());
    }
    publish::sync_dir(&stage.0)?;
    crate::guard::check();
    publish::publish(&stage.0, &dst)?;
    stage.1 = true;
    Ok(crate::buildinfo::stamp(
        json!({"directory":dst,"manifest":dst.join("manifest.json"),"manifest_sha256":sha,
        "sample_frames":t.sample_frames,"layout_decisions":decisions,"versions":versions,"common_gain_per_layout":true,
        "all_source_words_verified":true,"actual_outputs_verified":true,"project_changed":false,"loudness_certified":false}),
    ))
}
pub(super) fn command() -> Command {
    let rule = json!({"type":"object","additionalProperties":false,"required":["layout","target_lufs","tolerance_lu","max_true_peak_dbtp"],"properties":{
        "layout":{"enum":["stereo","surround51","surround71"]},"target_lufs":{"type":"number","minimum":-40,"maximum":-8},
        "tolerance_lu":{"type":"number","minimum":0.05,"maximum":3},"max_true_peak_dbtp":{"type":"number","minimum":-24,"maximum":0}}});
    let mut schema = obj(
        vec![
            (
                "directory",
                s("reviewed native FLOAT32 localization directory"),
            ),
            (
                "expected_manifest_sha256",
                json!({"type":"string","pattern":"^[a-f0-9]{64}$"}),
            ),
            (
                "dest_dir",
                s("new absolute shared mastering package directory"),
            ),
            (
                "deliveries",
                json!({"type":"array","minItems":3,"maxItems":3,"items":rule}),
            ),
            (
                "min_gain_db",
                json!({"type":"number","minimum":-96,"maximum":24,"default":-48}),
            ),
            (
                "max_gain_db",
                json!({"type":"number","minimum":-96,"maximum":24,"default":12}),
            ),
            (
                "container",
                json!({"enum":["auto","riff","rf64"],"default":"auto"}),
            ),
            (
                "max_output_mib",
                json!({"type":"integer","minimum":16,"maximum":MAX_OUTPUT_MIB,"default":1024}),
            ),
        ],
        &[
            "directory",
            "expected_manifest_sha256",
            "dest_dir",
            "deliveries",
        ],
    );
    schema["additionalProperties"] = json!(false);
    Command {
        name: "master_verified_native_localization",
        description: "Master reviewed native FLOAT32 localization versions and shared stored M&E into exact PCM24 stereo/5.1(side)/7.1 BWF RIFF or RF64. Explicit per-layout programme loudness targets and all-role true peak ceiling; complete intersections of gated BS.1770-5 Annex 1/3 loudness gain regions under common headroom, one deterministic gain per layout shared across every role (M&E peak-gated, not programme loudness-targeted). Actual reopened PCM24 word hashes, integrated LUFS and continuous 4x peaks including LFE must meet requested constraints before create-only publication. No limiter, dither, clipping, integer stem-additivity or loudness certification claim.",
        mutates: false,
        schema,
        run,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absolute_gate_discontinuity_retains_both_feasible_intervals() {
        let mut blocks = vec![1e-3, 3e-5];
        // Twenty weak equal blocks enter above +0.1 dB; their inclusion
        // lowers the relative mean enough to retain the mid-level block.
        blocks.extend([absolute() * 10f64.powf(-0.1 / 10.); 20]);
        let d = Interval {
            lo: -4.,
            hi: 4.,
            lo_open: false,
        };
        let feasible = satisfying(&blocks, -31.5, 0.15, d).unwrap();
        assert_eq!(feasible.len(), 2);
        assert!(feasible[0].hi < 0.1 && feasible[1].lo > 0.1);
        for i in &feasible {
            let v = gated(&blocks, i.lo + (i.hi - i.lo) * 0.5)
                .integrated_lufs
                .unwrap();
            assert!((v + 31.5).abs() < 0.15);
        }
    }
    #[test]
    fn complete_gated_intervals_and_intersection_match_dense_oracle() {
        let a = [1e-3, 1e-3, 5e-4, 2e-7, 2e-7, 1e-8, 0.];
        let b = [9e-4, 8e-4, 5e-4, 4e-7, 4e-7, 2e-8, 0.];
        let d = Interval {
            lo: -24.,
            hi: 18.,
            lo_open: false,
        };
        let x = satisfying(&a, -32., 0.8, d).unwrap();
        let y = satisfying(&b, -32., 0.8, d).unwrap();
        let common = intersect_sets(&x, &y);
        assert!(!common.is_empty());
        for i in 0..4200 {
            let gain = -24. + i as f64 / 100. + 0.00123;
            let wanted = [&a[..], &b[..]].iter().all(|b| {
                gated(b, gain)
                    .integrated_lufs
                    .is_some_and(|v| (v + 32.).abs() <= 0.8)
            });
            let actual = common.iter().any(|v| {
                if v.lo_open {
                    gain > v.lo && gain <= v.hi
                } else {
                    gain >= v.lo && gain <= v.hi
                }
            });
            assert_eq!(actual, wanted, "gain {gain}");
        }
        assert!(
            intersection(
                Interval {
                    lo: 1.,
                    hi: 2.,
                    lo_open: true
                },
                Interval {
                    lo: 0.,
                    hi: 1.,
                    lo_open: false
                }
            )
            .is_none()
        );
        assert_eq!(pcm24(0.5 / 8388608.).unwrap(), 1);
        assert_eq!(pcm24(-0.5 / 8388608.).unwrap(), -1);
        assert!(pcm24(1.).is_err());
    }
}
