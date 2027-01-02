//! Reviewed hard-clipped production recorder recovery. The constrained
//! minimum-curvature objective is inspired by Harvilla/Stern's CBAR
//! (INTERSPEECH 2014); no inferred thresholds or missing original identity.
//! Only explicit complete exact rail plateaux are variables. All other
//! selected PCM24 words lift exactly to f32. A bounded active-set solve
//! preserves the clipping inequalities and reports a KKT residual.
use super::*;
use crate::ext::verified_project_package as publish;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::BufWriter;

const SCALE: f64 = 8388608.;
const MAX_GROUP: usize = 256;
const MAX_WORDS: u64 = 16 * 1024 * 1024;
const MAX_REPAIRED: usize = 65536;
const MAX_RUNS: usize = 8192;
const MAX_KKT: f64 = 1e-8;
const ACTIVE_TOL: f64 = 1e-10;
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Polarity {
    Positive,
    Negative,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Run {
    start_sample: u64, // absolute source-file sample index, not crop-local
    sample_frames: u64,
    polarity: Polarity,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Channel {
    interleave_index: u32,
    recorder_channel_index: u32,
    positive_rail_code: Option<i32>,
    negative_rail_code: Option<i32>,
    runs: Vec<Run>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_path: String,
    expected_sha256: String,
    dest_dir: String,
    start_sample: u64,
    sample_frames: u64,
    max_reconstructed_abs: f64,
    channels: Vec<Channel>,
    #[serde(default = "default_output")]
    max_output_mib: u64,
}
fn default_output() -> u64 {
    128
}
fn peak_limit(x: f64) -> Result<f64, String> {
    if !(0.01..=8.).contains(&x) {
        return Err(
            "declipping requires explicit finite reconstructed absolute ceiling .01..8".into(),
        );
    }
    let y = x as f32;
    // Select a representable f32 ceiling not exceeding the caller's bound.
    Ok(if y as f64 > x {
        f32::from_bits(y.to_bits() - 1) as f64
    } else {
        y as f64
    })
}
fn validate(req: &Request) -> Result<f64, String> {
    let cap = peak_limit(req.max_reconstructed_abs)?;
    let end = req
        .start_sample
        .checked_add(req.sample_frames)
        .ok_or("declipping crop extent overflow")?;
    if req.sample_frames < 6
        || req.sample_frames > MAX_EXTRACT_SECONDS * 96000
        || !(1..=8).contains(&req.channels.len())
        || !(1..=256).contains(&req.max_output_mib)
    {
        return Err(
            "declipping needs 1..8 explicit channels, bounded crop and max_output_mib 1..256"
                .into(),
        );
    }
    let mut phys = BTreeSet::new();
    let mut rec = BTreeSet::new();
    let mut runs = 0usize;
    let mut words = 0usize;
    for c in &req.channels {
        if !(1..=8).contains(&c.interleave_index)
            || c.recorder_channel_index == 0
            || !phys.insert(c.interleave_index)
            || !rec.insert(c.recorder_channel_index)
        {
            return Err(
                "declipping requires distinct explicit physical and recorder channel identities"
                    .into(),
            );
        }
        if c.runs.is_empty() {
            if c.positive_rail_code.is_some() || c.negative_rail_code.is_some() {
                return Err("pass-through declipping channels must omit clipping rails".into());
            }
            continue;
        }
        let (p, n) = c.positive_rail_code.zip(c.negative_rail_code).ok_or(
            "declipping requires both reviewed signed PCM24 rail codes for a repaired mic",
        )?;
        if !(1..=8388607).contains(&p)
            || !(-8388608..=-1).contains(&n)
            || (p as f64 / SCALE).max(-(n as f64) / SCALE) >= cap
        {
            return Err(
                "declipping needs valid signed PCM24 rails below explicit reconstruction ceiling"
                    .into(),
            );
        }
        let mut prev = req.start_sample;
        let mut last_sign = None;
        for run in &c.runs {
            let e = run
                .start_sample
                .checked_add(run.sample_frames)
                .ok_or("declipping run extent overflow")?;
            if !(2..=MAX_GROUP as u64).contains(&run.sample_frames)
                || run.start_sample < req.start_sample + 2
                || e > end - 2
                || run.start_sample < prev
                || (run.start_sample == prev && last_sign == Some(run.polarity))
            {
                return Err("declipping requires sorted complete nonoverlapping 2..256-sample plateaux with reliable context inside crop".into());
            }
            prev = e;
            last_sign = Some(run.polarity);
            runs = runs.checked_add(1).ok_or("declipping run count overflow")?;
            words = words
                .checked_add(run.sample_frames as usize)
                .ok_or("declipping sample count overflow")?;
            if runs > MAX_RUNS || words > MAX_REPAIRED {
                return Err("declipping explicit reconstruction sample/run budget exceeded".into());
            }
        }
    }
    if runs == 0 {
        return Err("declipping requires at least one reviewed hard-clipped run".into());
    }
    let total = req
        .sample_frames
        .checked_mul(req.channels.len() as u64)
        .ok_or("declipping aggregate samples overflow")?;
    if total > MAX_WORDS
        || total > crate::guard::effective_limits().max_samples
        || total
            .checked_mul(4)
            .and_then(|v| v.checked_add(1024 * 1024))
            .is_none_or(|v| v > req.max_output_mib * 1024 * 1024)
    {
        return Err("declipping exceeds explicit aggregate sample or output budget".into());
    }
    Ok(cap)
}
fn pcm24(b: &[u8]) -> i32 {
    i32::from_le_bytes([b[0], b[1], b[2], if b[2] & 0x80 != 0 { 255 } else { 0 }])
}
fn lift(v: i32) -> f32 {
    (v as f64 / SCALE) as f32
}

// H = D^T D on the selected variables, with exact trusted neighbors in
// the linear term. Its bandwidth is at most two, even after fixing some
// variables; banded Cholesky therefore avoids a cubic dense solve.
struct Qp {
    band: Vec<[f64; 3]>,
    b: Vec<f64>,
    lo: Vec<f64>,
    hi: Vec<f64>,
}
impl Qp {
    fn new(n: usize) -> Self {
        Self {
            band: vec![[0.; 3]; n],
            b: vec![0.; n],
            lo: vec![0.; n],
            hi: vec![0.; n],
        }
    }
    fn h(&self, i: usize, j: usize) -> f64 {
        let (a, b) = (i.max(j), i.min(j));
        if a - b <= 2 { self.band[a][a - b] } else { 0. }
    }
    fn grad(&self, x: &[f64]) -> Vec<f64> {
        (0..x.len())
            .map(|i| {
                self.b[i]
                    + (i.saturating_sub(2)..(i + 3).min(x.len()))
                        .map(|j| self.h(i, j) * x[j])
                        .sum::<f64>()
            })
            .collect()
    }
    fn residual(&self, x: &[f64], g: &[f64]) -> f64 {
        (0..x.len())
            .map(|i| {
                let v = if x[i] == self.lo[i] {
                    g[i].min(0.)
                } else if x[i] == self.hi[i] {
                    g[i].max(0.)
                } else {
                    g[i]
                };
                v.abs()
                    .max((self.lo[i] - x[i]).max(0.))
                    .max((x[i] - self.hi[i]).max(0.))
            })
            .fold(0., f64::max)
    }
    fn stationary(&self, x: &[f64], active: &[i8], free: &[usize]) -> Result<Vec<f64>, String> {
        let n = free.len();
        let mut l = vec![[0.; 3]; n];
        let mut rhs = vec![0.; n];
        for i in 0..n {
            let k = free[i];
            rhs[i] = -self.b[k]
                - (k.saturating_sub(2)..(k + 3).min(x.len()))
                    .filter(|&j| active[j] != 0)
                    .map(|j| self.h(k, j) * x[j])
                    .sum::<f64>();
            if i >= 2 {
                l[i][2] = self.h(k, free[i - 2]) / l[i - 2][0];
            }
            if i >= 1 {
                l[i][1] = (self.h(k, free[i - 1]) - l[i][2] * l[i - 1][1]) / l[i - 1][0];
            }
            let d = self.h(k, k) - l[i][1] * l[i][1] - l[i][2] * l[i][2];
            if !d.is_finite() || d <= 1e-15 {
                return Err(
                    "declipping nonpositive/ill-conditioned bounded curvature system".into(),
                );
            }
            l[i][0] = d.sqrt();
        }
        for i in 0..n {
            let a = if i >= 1 { l[i][1] * rhs[i - 1] } else { 0. };
            let b = if i >= 2 { l[i][2] * rhs[i - 2] } else { 0. };
            rhs[i] = (rhs[i] - a - b) / l[i][0];
        }
        for i in (0..n).rev() {
            let a = if i + 1 < n {
                l[i + 1][1] * rhs[i + 1]
            } else {
                0.
            };
            let b = if i + 2 < n {
                l[i + 2][2] * rhs[i + 2]
            } else {
                0.
            };
            rhs[i] = (rhs[i] - a - b) / l[i][0];
        }
        if rhs.iter().any(|v| !v.is_finite()) {
            return Err("declipping nonfinite bounded stationary solution".into());
        }
        Ok(rhs)
    }
    fn solve(&self, initial: &[f64]) -> Result<(Vec<f64>, usize, f64), String> {
        let n = initial.len();
        let mut x = initial.to_vec();
        let mut active: Vec<i8> = (0..n)
            .map(|i| if x[i] == self.lo[i] { -1 } else { 1 })
            .collect();
        // Every newly free variable either reaches the exact constrained
        // stationary point or stops at the first blocking bound. Release
        // the worst violated multiplier only from a feasible stationary set.
        // Exhaustion is an error; never publish an unconverged approximation.
        for it in 1..=(8 * n + 128) {
            if it % 32 == 1 {
                crate::guard::check();
            }
            let free: Vec<_> = (0..n).filter(|&i| active[i] == 0).collect();
            if !free.is_empty() {
                let y = self.stationary(&x, &active, &free)?;
                let mut alpha = 1.;
                let mut hit = None;
                for (&i, &v) in free.iter().zip(&y) {
                    let candidate = if v < self.lo[i] {
                        Some(((self.lo[i] - x[i]) / (v - x[i]), -1))
                    } else if v > self.hi[i] {
                        Some(((self.hi[i] - x[i]) / (v - x[i]), 1))
                    } else {
                        None
                    };
                    if let Some((t, s)) = candidate {
                        if !t.is_finite() {
                            return Err("declipping invalid active-set line search".into());
                        }
                        if t < alpha || (t == alpha && hit.is_none()) {
                            alpha = t.clamp(0., 1.);
                            hit = Some((i, s));
                        }
                    }
                }
                if let Some((i, s)) = hit {
                    for (&j, &v) in free.iter().zip(&y) {
                        x[j] = (x[j] + alpha * (v - x[j])).clamp(self.lo[j], self.hi[j]);
                    }
                    active[i] = s;
                    x[i] = if s < 0 { self.lo[i] } else { self.hi[i] };
                    continue;
                }
                for (&i, &v) in free.iter().zip(&y) {
                    x[i] = v;
                }
            }
            let g = self.grad(&x);
            let residual = self.residual(&x, &g);
            if g.iter().any(|v| !v.is_finite()) {
                return Err("declipping nonfinite KKT gradient".into());
            }
            if residual <= ACTIVE_TOL {
                return Ok((x, it, residual));
            }
            let mut worst = ACTIVE_TOL;
            let mut release = None;
            for i in 0..n {
                let violation = if active[i] < 0 {
                    -g[i]
                } else if active[i] > 0 {
                    g[i]
                } else {
                    0.
                };
                if violation > worst {
                    worst = violation;
                    release = Some(i);
                }
            }
            if let Some(i) = release {
                active[i] = 0;
            } else if residual <= MAX_KKT {
                return Ok((x, it, residual));
            } else {
                return Err("declipping bounded solve failed stationary KKT residual".into());
            }
        }
        Err("declipping active-set iteration budget exhausted before KKT convergence".into())
    }
}
#[derive(Serialize, Debug)]
struct GroupReport {
    start_sample: u64,
    end_sample_exclusive: u64,
    unknown_samples: usize,
    active_set_iterations: usize,
    kkt_max_abs: f64,
    rounded_kkt_max_abs: f64,
    curvature_before: f64,
    curvature_after: f64,
    curvature_after_float32: f64,
    reconstructed_samples: usize,
}
fn curvature(x: &[f64]) -> f64 {
    x.windows(3)
        .map(|v| (v[0] - 2. * v[1] + v[2]).powi(2))
        .sum()
}
fn reconstruct_group(
    samples: &[i32],
    crop_start: u64,
    runs: &[Run],
    pos: i32,
    neg: i32,
    cap: f64,
) -> Result<(BTreeMap<usize, f32>, GroupReport), String> {
    let first = (runs[0].start_sample - crop_start) as usize;
    let last = runs.last().unwrap();
    let end = (last.start_sample + last.sample_frames - crop_start) as usize;
    let a = first
        .checked_sub(2)
        .ok_or("declipping missing left reliable context")?;
    let z = end
        .checked_add(2)
        .filter(|v| *v <= samples.len())
        .ok_or("declipping missing right reliable context")?;
    if z - a > MAX_GROUP * 2 + 4 {
        return Err("declipping coupled group extent budget exceeded".into());
    }
    let raw = &samples[a..z];
    let mut vars = vec![None; raw.len()];
    let mut idx = vec![];
    let mut signs = vec![];
    for r in runs {
        let local = (r.start_sample - crop_start) as usize - a;
        let want = if r.polarity == Polarity::Positive {
            pos
        } else {
            neg
        };
        for i in local..local + r.sample_frames as usize {
            if raw[i] != want {
                return Err("declipping reviewed run is not an actual exact constant PCM24 signed rail plateau".into());
            }
            if idx.len() == MAX_GROUP {
                return Err("declipping coupled group unknown sample budget exceeded".into());
            }
            vars[i] = Some(idx.len());
            idx.push(i);
            signs.push(r.polarity);
        }
    }
    for (i, &v) in raw.iter().enumerate() {
        if vars[i].is_none() && !(neg < v && v < pos) {
            return Err("declipping incomplete plateau or nonreliable surrounding context contradicts reviewed hard rails".into());
        }
    }
    let mut data: Vec<_> = raw.iter().map(|&v| v as f64 / SCALE).collect();
    let before = curvature(&data);
    let n = idx.len();
    let mut q = Qp::new(n);
    let mut initial = Vec::with_capacity(n);
    for (j, &i) in idx.iter().enumerate() {
        initial.push(data[i]);
        (q.lo[j], q.hi[j]) = if signs[j] == Polarity::Positive {
            (data[i], cap)
        } else {
            (-cap, data[i])
        };
    }
    for i in 0..raw.len() - 2 {
        let c = [1., -2., 1.];
        let fixed = (0..3)
            .filter(|k| vars[i + k].is_none())
            .map(|k| c[k] * data[i + k])
            .sum::<f64>();
        for j in 0..3 {
            if let Some(w) = vars[i + j] {
                q.b[w] += c[j] * fixed;
                for k in 0..=j {
                    if let Some(v) = vars[i + k] {
                        q.band[w][w - v] += c[j] * c[k];
                    }
                }
            }
        }
    }
    let (x, it, kkt) = q.solve(&initial)?;
    for (j, &i) in idx.iter().enumerate() {
        data[i] = x[j];
    }
    let after = curvature(&data);
    if !after.is_finite() || after > before + 1e-12 * before.max(1.) || kkt > MAX_KKT {
        return Err("declipping constrained curvature/KKT acceptance failed".into());
    }
    let mut patches = BTreeMap::new();
    let mut changed = 0;
    let mut rounded = Vec::with_capacity(n);
    for (j, &i) in idx.iter().enumerate() {
        let y = x[j] as f32;
        if !y.is_finite() || (y as f64) < q.lo[j] || (y as f64) > q.hi[j] {
            return Err(
                "declipping rounded FLOAT32 reconstruction violates reviewed bounds".into(),
            );
        }
        if y.to_bits() != lift(raw[i]).to_bits() {
            changed += 1;
        }
        patches.insert(a + i, y);
        data[i] = y as f64;
        rounded.push(y as f64);
    }
    // H = D^T D has max absolute row sum 16. The actual f32
    // quantization may perturb a feasible optimizer's stationarity by at
    // most that norm times half-ULP. Rails and the effective cap are exact
    // f32 representable, so an active bound cannot round into the interior.
    let rounded_residual = q.residual(&rounded, &q.grad(&rounded));
    let rounded_after = curvature(&data);
    if !rounded_residual.is_finite()
        || rounded_residual > MAX_KKT + 16. * cap * 2f64.powi(-24)
        || !rounded_after.is_finite()
        || rounded_after > before + 1e-8 * before.max(1.)
    {
        return Err("declipping actual FLOAT32 rounded KKT/curvature acceptance failed".into());
    }
    Ok((
        patches,
        GroupReport {
            start_sample: crop_start + first as u64,
            end_sample_exclusive: crop_start + end as u64,
            unknown_samples: n,
            active_set_iterations: it,
            kkt_max_abs: kkt,
            rounded_kkt_max_abs: rounded_residual,
            curvature_before: before,
            curvature_after: after,
            curvature_after_float32: rounded_after,
            reconstructed_samples: changed,
        },
    ))
}
fn reconstruct(
    samples: &[i32],
    start: u64,
    c: &Channel,
    cap: f64,
) -> Result<(BTreeMap<usize, f32>, Vec<GroupReport>), String> {
    let mut patches = BTreeMap::new();
    let mut reports = vec![];
    if c.runs.is_empty() {
        return Ok((patches, reports));
    }
    let (pos, neg) = c
        .positive_rail_code
        .zip(c.negative_rail_code)
        .ok_or("missing reviewed rails")?;
    let mut first = 0;
    while first < c.runs.len() {
        crate::guard::check();
        let mut end = first + 1;
        while end < c.runs.len()
            && c.runs[end].start_sample
                - (c.runs[end - 1].start_sample + c.runs[end - 1].sample_frames)
                < 2
        {
            end += 1;
        }
        let (p, r) = reconstruct_group(samples, start, &c.runs[first..end], pos, neg, cap)?;
        patches.extend(p);
        reports.push(r);
        first = end;
    }
    if !reports.iter().any(|r| r.reconstructed_samples > 0) {
        return Err(
            "declipping reviewed mic has no changed FLOAT32 reconstruction under bounded objective"
                .into(),
        );
    }
    Ok((patches, reports))
}

fn read_crop(snapshot: &Path, r: &wire::Recording, req: &Request) -> Result<Vec<Vec<i32>>, String> {
    let (mut f, st) = guarded_input(snapshot)?;
    if st.0 != r.bytes {
        return Err("declipping snapshot extent changed".into());
    }
    let align = r.format.align() as usize;
    let offset = r
        .data_offset
        .checked_add(req.start_sample * align as u64)
        .ok_or("declipping source crop offset overflow")?;
    f.seek(SeekFrom::Start(offset)).map_err(io)?;
    let n = req.sample_frames as usize;
    crate::audio::reserve_audio(n * req.channels.len() * 4 + FRAME_BLOCK * align)
        .map_err(|e| e.to_string())?;
    let mut selected: Vec<Vec<i32>> = req.channels.iter().map(|_| Vec::new()).collect();
    for p in &mut selected {
        p.try_reserve_exact(n).map_err(|e| e.to_string())?;
    }
    let mut buf = vec![0; FRAME_BLOCK * align];
    let mut left = n;
    let mut sha = Sha256::new();
    while left > 0 {
        crate::guard::check();
        let k = left.min(FRAME_BLOCK);
        let b = &mut buf[..k * align];
        f.read_exact(b).map_err(io)?;
        sha.update(b);
        for frame in b.chunks_exact(align) {
            for (c, row) in req.channels.iter().zip(&mut selected) {
                let i = (c.interleave_index as usize - 1) * 3;
                row.push(pcm24(&frame[i..i + 3]));
            }
        }
        left -= k;
    }
    if !unchanged(&f, snapshot, st)?
        || r.selected_hash.as_deref() != Some(sha.finish_hex().as_str())
    {
        return Err(
            "declipping actual selected source PCM SHA256 or snapshot identity changed".into(),
        );
    }
    Ok(selected)
}
fn header(r: &wire::Recording, reference: u64, frames: u64) -> Result<Vec<u8>, String> {
    let rate = r.format.rate;
    let mut bext = r.bext.derived(reference, None)?;
    bext.truncate(602);
    let mut history = r.bext.coding.clone();
    if !history.is_empty() && !history.ends_with("\r\n") {
        history.push_str("\r\n");
    }
    history.push_str(&format!(
        "A=PCM,F={rate},W=32,M=mono,T=Kimo derived IEEE FLOAT32 hard-clip reconstruction\r\n"
    ));
    if history.len() + 602 > 65536 {
        return Err("derived declipping BWF coding history exceeds bound".into());
    }
    bext.extend(history.as_bytes());
    // Native mono microphone, no inferred speaker role. IEEE_FLOAT is
    // indexed by actual physical/recorder identity in the manifest.
    let mut fmt = vec![];
    fmt.extend_from_slice(&3u16.to_le_bytes());
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&rate.to_le_bytes());
    fmt.extend_from_slice(&(rate * 4).to_le_bytes());
    fmt.extend_from_slice(&4u16.to_le_bytes());
    fmt.extend_from_slice(&32u16.to_le_bytes());
    fmt.extend_from_slice(&0u16.to_le_bytes());
    let count = u32::try_from(frames).map_err(|_| "declipping fact frame count overflow")?;
    let data = count
        .checked_mul(4)
        .ok_or("declipping output data overflow")?;
    let mut out = b"RIFF\0\0\0\0WAVE".to_vec();
    chunk(&mut out, b"fmt ", &fmt)?;
    chunk(&mut out, b"bext", &bext)?;
    chunk(&mut out, b"fact", &count.to_le_bytes())?;
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    let size = u32::try_from(out.len() as u64 + data as u64 - 8)
        .map_err(|_| "declipping RIFF size overflow")?;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(out)
}
fn out_word(samples: &[i32], patches: &BTreeMap<usize, f32>, i: usize) -> [u8; 4] {
    patches
        .get(&i)
        .copied()
        .unwrap_or_else(|| lift(samples[i]))
        .to_le_bytes()
}
fn write_channel(
    root: &Path,
    r: &wire::Recording,
    reference: u64,
    samples: &[i32],
    c: &Channel,
    declared: &Value,
    patches: &BTreeMap<usize, f32>,
    groups: &[GroupReport],
) -> Result<Value, String> {
    let file = format!("channel-{:02}.wav", c.interleave_index);
    let path = root.join(&file);
    let h = header(r, reference, samples.len() as u64)?;
    let file_bytes = h.len() as u64 + samples.len() as u64 * 4;
    let f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .map_err(io)?;
    let mut out = BufWriter::with_capacity(BLOCK, f);
    out.write_all(&h).map_err(io)?;
    let mut full = Sha256::new();
    full.update(&h);
    let mut data = Sha256::new();
    let mut original = Sha256::new();
    let mut buf = vec![0; FRAME_BLOCK * 4];
    let mut peak = 0f64;
    for a in (0..samples.len()).step_by(FRAME_BLOCK) {
        crate::guard::check();
        let n = (samples.len() - a).min(FRAME_BLOCK);
        for i in 0..n {
            let v = out_word(samples, patches, a + i);
            buf[i * 4..i * 4 + 4].copy_from_slice(&v);
            peak = peak.max((f32::from_le_bytes(v) as f64).abs());
            original.update(&samples[a + i].to_le_bytes()[..3]);
        }
        let b = &buf[..n * 4];
        out.write_all(b).map_err(io)?;
        full.update(b);
        data.update(b);
    }
    out.flush().map_err(io)?;
    out.get_ref().sync_all().map_err(io)?;
    drop(out);
    let file_sha = full.finish_hex();
    let data_sha = data.finish_hex();
    let source_sha = original.finish_hex();
    // Reopen actual file, check its entire header and every word, including
    // untouched source PCM24 exact f32 lift and all reconstructed samples.
    let (mut actual, st) = guarded_input(&path)?;
    if st.0 != file_bytes {
        return Err("declipping actual output extent differs".into());
    }
    let mut got = vec![0; h.len()];
    actual.read_exact(&mut got).map_err(io)?;
    if got != h {
        return Err("declipping actual output header differs".into());
    }
    let mut fs = Sha256::new();
    fs.update(&got);
    let mut ds = Sha256::new();
    for a in (0..samples.len()).step_by(FRAME_BLOCK) {
        crate::guard::check();
        let n = (samples.len() - a).min(FRAME_BLOCK);
        let b = &mut buf[..n * 4];
        actual.read_exact(b).map_err(io)?;
        fs.update(b);
        ds.update(b);
        for (i, v) in b.chunks_exact(4).enumerate() {
            if v != out_word(samples, patches, a + i) {
                return Err("declipping actual reopened FLOAT32 sample differs".into());
            }
        }
    }
    if actual.read(&mut [0]).map_err(io)? != 0
        || !unchanged(&actual, &path, st)?
        || fs.finish_hex() != file_sha
        || ds.finish_hex() != data_sha
    {
        return Err("declipping actual reopened file/payload SHA256 or identity differs".into());
    }
    let changed: usize = groups.iter().map(|g| g.reconstructed_samples).sum();
    let mut report = json!({"file":file,"file_bytes":file_bytes,"file_sha256":file_sha,"header_sha256":sha256_hex(&h),
        "data_sha256":data_sha,"data_bytes":samples.len()*4,"source_physical_pcm24_sha256":source_sha,"actual_sample_peak_linear":peak,
        "sample_rate":r.format.rate,"sample_frames":samples.len(),"bwf_time_reference":reference,"encoding":"float32","container":"RIFF",
        "non_admitted_words_exact":samples.len()-patches.len(),"reviewed_clipped_samples":patches.len(),"reconstructed_samples":changed});
    report.as_object_mut().unwrap().extend(json!({"selection":c,"source_declared_track":declared,"groups":groups,"actual_words_verified":true}).as_object().unwrap().clone());
    Ok(report)
}
fn run(_s: &mut Session, a: &Value) -> Result<Value, String> {
    let req: Request = serde_json::from_value(a.clone())
        .map_err(|e| format!("invalid reviewed declipping request: {e}"))?;
    let cap = validate(&req)?;
    let want = req.expected_sha256.as_str();
    if want.len() != 64
        || !want
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("complete reviewed declipping source SHA256 required".into());
    }
    let source = Path::new(&req.source_path);
    if !source.is_absolute() {
        return Err("declipping source_path must be absolute reviewed local BWF".into());
    }
    stamp(&fs::symlink_metadata(source).map_err(io)?)?;
    let source_name = source
        .file_name()
        .and_then(|v| v.to_str())
        .filter(|s| !s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control))
        .ok_or("invalid declipping source basename")?;
    let canonical = fs::canonicalize(source).map_err(io)?;
    let dest = publish::destination(&req.dest_dir)?;
    if canonical.starts_with(&dest) {
        return Err("declipping destination overlaps reviewed source".into());
    }
    let mut stage = Stage::new(
        dest.parent()
            .ok_or("declipping destination parent missing")?,
    )?;
    let snapshot = stage.0.join("reviewed-source.wav");
    let bytes = copy_hash(source, Some(&snapshot), want, None)?;
    let r = wire::scan(
        &snapshot,
        Some(wire::Crop {
            start: req.start_sample,
            count: req.sample_frames,
        }),
    )?;
    confirm(&r, Some(want))?;
    if r.bytes != bytes || !r.blocked.is_empty() {
        return Err(
            "declipping requires supported native PCM24 BWF metadata, no opaque source chunks"
                .into(),
        );
    }
    let m =
        read_meta(&r)?.ok_or("declipping requires actual reviewed iXML physical/recorder map")?;
    if !m.blocked.is_empty() {
        return Err("declipping refuses unsupported/contradictory source iXML metadata".into());
    }
    if req.sample_frames > MAX_EXTRACT_SECONDS * r.format.rate as u64 {
        return Err("declipping crop exceeds 120 seconds at native source rate".into());
    }
    let reference = r
        .bext
        .reference
        .checked_add(req.start_sample)
        .filter(|v| {
            v.checked_add(req.sample_frames)
                .is_some_and(|e| e <= wire::day(r.format.rate))
        })
        .ok_or("declipping native BWF reference crosses source day")?;
    let tracks = m.report["tracks"]
        .as_array()
        .ok_or("declipping needs actual iXML declared tracks")?;
    let mut declared = Vec::new();
    for c in &req.channels {
        let row = tracks
            .iter()
            .find(|x| x["interleave_index"] == c.interleave_index)
            .ok_or("declipping selected physical column absent from actual iXML")?;
        if c.interleave_index > r.format.channels as u32
            || row["channel_index"] != c.recorder_channel_index
        {
            return Err(
                "declipping explicit recorder identity differs from actual physical iXML map"
                    .into(),
            );
        }
        declared.push(row);
    }
    let samples = read_crop(&snapshot, &r, &req)?;
    // Audit all authored regions before writing any derived output.
    let restored: Vec<_> = samples
        .iter()
        .zip(&req.channels)
        .map(|(x, c)| reconstruct(x, req.start_sample, c, cap))
        .collect::<Result<_, _>>()?;
    let mut outputs = vec![];
    for (((x, c), d), (p, g)) in samples
        .iter()
        .zip(&req.channels)
        .zip(declared)
        .zip(&restored)
    {
        outputs.push(write_channel(&stage.0, &r, reference, x, c, d, p, g)?);
    }
    let mut manifest = json!({"schema":"kimo.native-production-hard-clip-restoration.1","source_filename":source_name,
        "source":report(&r,Some(&m)),"source_selected_interleaved_pcm24_sha256":r.selected_hash,
        "source_start_sample":req.start_sample,"sample_frames":req.sample_frames,"bwf_time_reference":reference,"sample_rate":r.format.rate,
        "requested_reconstruction_abs_ceiling":req.max_reconstructed_abs,"effective_float32_reconstruction_abs_ceiling":cap,"outputs":outputs});
    manifest.as_object_mut().unwrap().extend(json!({
        "objective":"bounded minimum squared second difference on coupled exact clipped plateaux (CBAR-inspired); fixed non-admitted samples",
        "algorithm":"deterministic banded SPD active-set least squares with audited KKT; independent per physical mic",
        "rail_policy":"explicit complete same-code plateaux; strict reliable surrounding context; no inferred clipping thresholds",
        "source_identity_retained_in_manifest":true,"derived_ixml_written":false,"derived_umid_and_loudness_cleared":true,
        "original_signal_identity_claimed":false,"source_replayed_or_modified":false,"actual_words_verified":true
    }).as_object().unwrap().clone());
    let raw = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let total = outputs
        .iter()
        .map(|o| o["file_bytes"].as_u64().unwrap())
        .sum::<u64>();
    if total
        .checked_add(raw.len() as u64)
        .is_none_or(|v| v > req.max_output_mib * 1024 * 1024)
    {
        return Err("declipping actual package exceeds explicit output bound".into());
    }
    let sha = write_exact(&stage.0.join("manifest.json"), &raw)?;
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
        &sha,
        Some(raw.len() as u64),
    )?;
    copy_hash(&snapshot, None, want, Some(bytes))?;
    // No duplicate original is published. The actual reviewed original
    // remains untouched at its source path; final live rehash rejects a
    // same-size/same-mtime mutation after the verified snapshot.
    fs::remove_file(&snapshot).map_err(io)?;
    copy_hash(source, None, want, Some(bytes))
        .map_err(|e| format!("reviewed declipping source changed: {e}"))?;
    if fs::canonicalize(source).map_err(io)? != canonical {
        return Err("reviewed declipping source path identity changed".into());
    }
    publish::sync_dir(&stage.0)?;
    crate::guard::check();
    publish::publish(&stage.0, &dest)?;
    stage.1 = true;
    Ok(crate::buildinfo::stamp(
        json!({"directory":dest,"manifest":dest.join("manifest.json"),"manifest_sha256":sha,
        "outputs":outputs,"source_sha256":want,"sample_rate":r.format.rate,"sample_frames":req.sample_frames,
        "bwf_time_reference":reference,"actual_words_verified":true,"source_unchanged":true,"project_changed":false,
        "original_signal_identity_claimed":false}),
    ))
}
pub(super) fn command() -> Command {
    let run_schema = json!({"type":"object","additionalProperties":false,"required":["start_sample","sample_frames","polarity"],"properties":{
        "start_sample":{"type":"integer","minimum":0},"sample_frames":{"type":"integer","minimum":2,"maximum":MAX_GROUP},
        "polarity":{"enum":["positive","negative"]}}});
    let channel = json!({"type":"object","additionalProperties":false,"required":["interleave_index","recorder_channel_index","runs"],"properties":{
        "interleave_index":{"type":"integer","minimum":1,"maximum":8},"recorder_channel_index":{"type":"integer","minimum":1},
        "positive_rail_code":{"type":"integer","minimum":1,"maximum":8388607},"negative_rail_code":{"type":"integer","minimum":-8388608,"maximum":-1},
        "runs":{"type":"array","maxItems":MAX_RUNS,"items":run_schema}}});
    let mut schema = obj(
        vec![
            (
                "source_path",
                s("absolute reviewed native PCM24 production BWF path"),
            ),
            (
                "expected_sha256",
                json!({"type":"string","pattern":"^[a-f0-9]{64}$"}),
            ),
            (
                "dest_dir",
                s("new absolute local derived microphone package directory"),
            ),
            ("start_sample", json!({"type":"integer","minimum":0})),
            (
                "sample_frames",
                json!({"type":"integer","minimum":6,"maximum":MAX_EXTRACT_SECONDS*96000}),
            ),
            (
                "max_reconstructed_abs",
                json!({"type":"number","minimum":0.01,"maximum":8.0}),
            ),
            (
                "channels",
                json!({"type":"array","minItems":1,"maxItems":8,"items":channel}),
            ),
            (
                "max_output_mib",
                json!({"type":"integer","minimum":1,"maximum":256,"default":128}),
            ),
        ],
        &[
            "source_path",
            "expected_sha256",
            "dest_dir",
            "start_sample",
            "sample_frames",
            "max_reconstructed_abs",
            "channels",
        ],
    );
    schema["additionalProperties"] = json!(false);
    Command {
        name: "restore_verified_native_hard_clipping",
        mutates: false,
        schema,
        run,
        description: "Recover explicitly reviewed real PCM24 hard-clipped production microphone plateaux on an exact 48/96 kHz native BWF sample clock. Actual physical/iXML recorder IDs, signed clip rails, complete runs and reliable surrounding context; bounded minimum-curvature active-set solve with KKT verification and explicit reconstruction headroom. Canonical mono FLOAT32 BWF outputs preserve every non-admitted PCM24 word exactly, retain >1 reconstructed values within ceiling and provenance, clear stale material/loudness identity; no threshold guessing, soft clipping, inferred clean original or project/source mutation. Actual reopened complete word hashes and final source rehash before create-only publication.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(start: u64, size: u64, polarity: Polarity) -> Run {
        Run {
            start_sample: start,
            sample_frames: size,
            polarity,
        }
    }
    #[test]
    fn curvature_recovers_symmetric_parabola_and_only_admitted_words() {
        // y = .5 - (x-4)^2/32, sample 3..5 hit +.4 rail;
        // the curvature minimum through exact four known neighbors is
        // the quadratic continuation under the explicit clip constraints.
        let q = |i: i32| ((0.5 - (i - 4).pow(2) as f64 / 32.) * SCALE) as i32;
        let rail = (0.4 * SCALE) as i32;
        let raw: Vec<_> = (0..9).map(|i| q(i).min(rail)).collect();
        // i=3..5 are truly >rail. i=2,6 are reliable.
        let (p, r) = reconstruct_group(
            &raw,
            0,
            &[run(3, 3, Polarity::Positive)],
            rail,
            -4000000,
            1.,
        )
        .unwrap();
        assert_eq!(p.len(), 3);
        assert!(r.kkt_max_abs < MAX_KKT && r.curvature_after < r.curvature_before);
        for i in 3..6 {
            assert!((p[&i] as f64 - q(i as i32) as f64 / SCALE).abs() < 1e-7);
        }
    }
    #[test]
    fn constrained_active_bound_and_actual_rail_checks() {
        let p = 4000000;
        let raw = vec![0, 2000000, p, p, p, 2000000, 0];
        let (x, r) =
            reconstruct_group(&raw, 50, &[run(52, 3, Polarity::Positive)], p, -p, 0.5).unwrap();
        assert_eq!(x[&3], 0.5);
        assert!(r.kkt_max_abs < MAX_KKT);
        assert!(
            reconstruct_group(&raw, 50, &[run(53, 2, Polarity::Positive)], p, -p, 1.)
                .unwrap_err()
                .contains("context")
        );
        assert!(
            reconstruct_group(&raw, 50, &[run(52, 3, Polarity::Negative)], p, -p, 1.)
                .unwrap_err()
                .contains("plateau")
        );
    }
}
