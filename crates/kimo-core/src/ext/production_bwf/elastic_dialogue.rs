//! Reviewed variable-duration performance conform with exact protected
//! sample islands. FilmCraft's audited raised-cosine WSOLA geometry, adapted
//! to finite endpoint-constrained shared-microphone grain paths. No speech
//! recognition, guessed lip sync, independent microphone drift or SRC.
use super::*;
use crate::ext::verified_project_package as publish;
use kimo_fc_audio::stretch::Wsola;
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, io::BufWriter};

const RATE: u32 = 48000;
const SCALE: f64 = 8388608.;
const HOP: usize = 720;
const TOL: usize = 384;
const BEAM: usize = 4;
const COARSE_KEEP: usize = 4;
const COARSE_STRIDE: usize = 4;
const MAX_SPAN: usize = 4 * RATE as usize;
const MAX_TOTAL: usize = 20 * RATE as usize;
const MAX_CORR_WORK: u64 = 512 * 1024 * 1024;
const QUIET_RMS: f64 = 1e-4;
const MIN_GAIN_RATIO: f64 = 0.5;
const MAX_GAIN_RATIO: f64 = 2.;
const MAX_DC_STEP_IN_AC_RMS: f64 = 0.25;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mic {
    interleave_index: u32,
    recorder_channel_index: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Copy,
    Elastic,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Span {
    mode: Mode,
    source_frames: usize,
    target_frames: usize,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum ClockValue {
    Number(u64),
    Decimal(String),
}
fn read_clock<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    match ClockValue::deserialize(d)? {
        ClockValue::Number(v) => Ok(v),
        ClockValue::Decimal(s) => {
            if s.is_empty() || s.len() > 10 || !s.bytes().all(|b| b.is_ascii_digit()) {
                return Err(serde::de::Error::custom(
                    "target BWF clock needs exact native integer",
                ));
            }
            s.parse().map_err(serde::de::Error::custom)
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_path: String,
    expected_sha256: String,
    dest_dir: String,
    source_start_sample: u64,
    #[serde(deserialize_with = "read_clock")]
    target_bwf_time_reference: u64,
    microphones: Vec<Mic>,
    spans: Vec<Span>,
    min_overlap_correlation: f64,
}
struct Extent {
    source: usize,
    target: usize,
    work: u64,
    mics: Vec<Mic>,
}
fn validate(q: &Request) -> Result<Extent, String> {
    if !(1..=4).contains(&q.microphones.len())
        || !(2..=16).contains(&q.spans.len())
        || !(0.70..=0.99).contains(&q.min_overlap_correlation)
    {
        return Err("elastic conform needs 1..4 reviewed microphones, 2..16 explicitly bounded copy/elastic spans and minimum shared overlap correlation .70.. .99".into());
    }
    let mut mics = q.microphones.clone();
    mics.sort_by_key(|m| m.interleave_index);
    let (mut col, mut rec) = (BTreeSet::new(), BTreeSet::new());
    for m in &mics {
        if !(1..=8).contains(&m.interleave_index)
            || m.recorder_channel_index == 0
            || !col.insert(m.interleave_index)
            || !rec.insert(m.recorder_channel_index)
        {
            return Err("elastic conform requires distinct reviewed physical and recorder microphone identities".into());
        }
    }
    let (mut source, mut target, mut work, mut protected, mut elastic) =
        (0usize, 0usize, 0u64, false, false);
    for s in &q.spans {
        if s.source_frames == 0
            || s.target_frames == 0
            || s.source_frames > MAX_TOTAL
            || s.target_frames > MAX_TOTAL
        {
            return Err(
                "elastic conform spans require nonempty bounded native sample extents".into(),
            );
        }
        match s.mode {
            Mode::Copy => {
                if s.source_frames != s.target_frames {
                    return Err("elastic conform protected copy islands require identical source/target sample counts".into());
                }
                protected = true;
            }
            Mode::Elastic => {
                if s.source_frames == s.target_frames
                    || s.target_frames < 4 * HOP
                    || s.source_frames > MAX_SPAN
                    || s.target_frames > MAX_SPAN
                    || s.target_frames * 5 < s.source_frames * 4
                    || s.target_frames * 4 > s.source_frames * 5
                {
                    return Err("elastic conform variable spans require 0.8..1.25 target/source ratio, unequal counts, at least four 15ms output hops and at most four seconds".into());
                }
                elastic = true;
                let count = s.target_frames.div_ceil(HOP) as u64;
                let candidates = (2 * TOL + 1) as u64;
                let coarse = candidates * HOP.div_ceil(COARSE_STRIDE) as u64;
                let fine = (COARSE_KEEP * 5 + 2) as u64 * HOP as u64;
                let cost = count * BEAM as u64 * (coarse + fine) * mics.len() as u64;
                work = work
                    .checked_add(cost)
                    .ok_or("elastic conform bounded correlation work overflow")?;
            }
        }
        source = source
            .checked_add(s.source_frames)
            .ok_or("elastic conform source sample extent overflow")?;
        target = target
            .checked_add(s.target_frames)
            .ok_or("elastic conform target sample extent overflow")?;
    }
    if !protected
        || !elastic
        || source > MAX_TOTAL
        || target > MAX_TOTAL
        || work > MAX_CORR_WORK
        || source.max(target) as u64 * mics.len() as u64
            > crate::guard::effective_limits().max_samples
    {
        return Err("elastic conform requires real protected and elastic spans within 20s, aggregate sample and bounded grain correlation work budget".into());
    }
    if q.target_bwf_time_reference
        .checked_add(target as u64)
        .is_none_or(|v| v > wire::day(RATE))
        || q.source_start_sample
            .checked_add(source as u64)
            .is_none_or(|v| v > wire::day(RATE))
    {
        return Err(
            "elastic conform exact source/target native sample clock crosses supported day".into(),
        );
    }
    Ok(Extent {
        source,
        target,
        work,
        mics,
    })
}
type Sample = [i32; 4];
type Out = [f32; 4];
fn pcm24(b: &[u8]) -> i32 {
    i32::from_le_bytes([b[0], b[1], b[2], if b[2] & 128 != 0 { 255 } else { 0 }])
}
fn lift(x: Sample) -> Out {
    x.map(|v| (v as f64 / SCALE) as f32)
}
fn read_source(
    path: &Path,
    r: &wire::Recording,
    q: &Request,
    e: &Extent,
) -> Result<Vec<Sample>, String> {
    let (mut f, st) = guarded_input(path)?;
    if st.0 != r.bytes {
        return Err("elastic conform private source snapshot extent differs".into());
    }
    let align = r.format.align() as usize;
    let offset = r
        .data_offset
        .checked_add(q.source_start_sample * align as u64)
        .ok_or("elastic conform native source offset overflow")?;
    f.seek(SeekFrom::Start(offset)).map_err(io)?;
    crate::audio::reserve_audio((e.source + e.target) * 16 + FRAME_BLOCK * align)
        .map_err(|e| e.to_string())?;
    let mut samples = Vec::with_capacity(e.source);
    let mut buf = vec![0u8; FRAME_BLOCK * align];
    let mut hash = Sha256::new();
    let mut left = e.source;
    while left > 0 {
        crate::guard::check();
        let k = left.min(FRAME_BLOCK);
        let b = &mut buf[..k * align];
        f.read_exact(b).map_err(io)?;
        hash.update(b);
        for frame in b.chunks_exact(align) {
            let mut row = [0i32; 4];
            for (i, m) in e.mics.iter().enumerate() {
                let at = (m.interleave_index as usize - 1) * 3;
                row[i] = pcm24(&frame[at..at + 3]);
            }
            samples.push(row);
        }
        left -= k;
    }
    if !unchanged(&f, path, st)?
        || r.selected_hash.as_deref() != Some(hash.finish_hex().as_str())
        || samples.len() != e.source
    {
        return Err(
            "elastic conform actual consumed source support PCM SHA or extent differs".into(),
        );
    }
    Ok(samples)
}
/// An isolated high-energy derivative can be spread or duplicated by
/// waveform-similarity retiming. The reviewed copy islands are the
/// correct path for these events, not aggressive elastic synthesis.
fn transient_gate(x: &[Sample], nc: usize) -> Result<(), String> {
    crate::audio::reserve_audio((x.len() + 1) * 8).map_err(|e| e.to_string())?;
    let mut prefix = vec![0.; x.len() + 1];
    for ch in 0..nc {
        prefix[0] = 0.;
        prefix[1] = 0.;
        for i in 1..x.len() {
            if i % 4096 == 0 {
                crate::guard::check();
            }
            let d = (x[i][ch] as f64 - x[i - 1][ch] as f64) / SCALE;
            prefix[i + 1] = prefix[i] + d * d;
        }
        for i in 1..x.len() {
            if i % 4096 == 0 {
                crate::guard::check();
            }
            let d = (x[i][ch] as f64 - x[i - 1][ch] as f64) / SCALE;
            let sq = d * d;
            let local = prefix[(i + 33).min(x.len())] - prefix[i.saturating_sub(31)];
            if sq > 0.0001 && sq >= 0.25 * local {
                return Err(format!(
                    "elastic conform unprotected isolated hard transient at source span sample {i}, microphone {}; mark it as an exact copy island",
                    ch + 1
                ));
            }
        }
    }
    Ok(())
}
/// Each output span partitions its exact sample extent into nearly equal
/// FilmCraft-sized hops. Arbitrary record anchors need not be rounded to
/// multiples of 720. First/last hops will be exact native copies.
fn hops(n: usize) -> Vec<usize> {
    let k = n.div_ceil(HOP);
    let (base, extra) = (n / k, n % k);
    (0..k).map(|i| base + usize::from(i < extra)).collect()
}
#[derive(Clone, Copy, Debug, Serialize)]
struct Match {
    minimum: f64,
    mean: f64,
    quiet: bool,
}
fn overlap_score(
    x: &[Sample],
    a: usize,
    b: usize,
    len: usize,
    nc: usize,
    stride: usize,
) -> Option<Match> {
    let (aa, bb) = (
        x.get(a..a.checked_add(len)?)?,
        x.get(b..b.checked_add(len)?)?,
    );
    let n = len.div_ceil(stride) as f64;
    let quiet_sq = (QUIET_RMS * SCALE).powi(2) * n;
    let (mut ex, mut ey, mut xy) = ([0f64; 4], [0f64; 4], [0f64; 4]);
    let (mut sx, mut sy) = ([0f64; 4], [0f64; 4]);
    for (u, v) in aa.iter().zip(bb).step_by(stride) {
        for c in 0..nc {
            let a = u[c] as f64;
            let b = v[c] as f64;
            ex[c] += a * a;
            ey[c] += b * b;
            xy[c] += a * b;
            sx[c] += a;
            sy[c] += b;
        }
    }
    let (mut minimum, mut sum, mut active) = (1f64, 0f64, 0usize);
    for c in 0..nc {
        let (a, b) = (ex[c], ey[c]);
        if a <= quiet_sq && b <= quiet_sq {
            continue;
        }
        if a <= quiet_sq || b <= quiet_sq {
            return None;
        }
        let ratio = (b / a).sqrt();
        if !(MIN_GAIN_RATIO..=MAX_GAIN_RATIO).contains(&ratio) {
            return None;
        }
        let raw = xy[c] / (a * b).sqrt();
        if !raw.is_finite() || raw.abs() > 1. + 1e-10 {
            return None;
        }
        // DC-biased signals can have high raw cosine even when all AC
        // oscillations cancel in crossfade. Score both raw and centered
        // components independently, and reject discontinuous DC levels.
        let ac_a = (a - sx[c] * sx[c] / n).max(0.);
        let ac_b = (b - sy[c] * sy[c] / n).max(0.);
        let dc_step = (sx[c] - sy[c]).abs() / n;
        let dc_limit = (QUIET_RMS * SCALE).max(MAX_DC_STEP_IN_AC_RMS * (ac_a.max(ac_b) / n).sqrt());
        if dc_step > dc_limit {
            return None;
        }
        let ac_rho = if ac_a <= quiet_sq && ac_b <= quiet_sq {
            // Legitimate constant or AC-quiet windows still require raw
            // activity, raw level/correlation and DC continuity.
            1.
        } else {
            if ac_a <= quiet_sq || ac_b <= quiet_sq {
                return None;
            }
            let ac_ratio = (ac_b / ac_a).sqrt();
            if !(MIN_GAIN_RATIO..=MAX_GAIN_RATIO).contains(&ac_ratio) {
                return None;
            }
            let ac = (xy[c] - sx[c] * sy[c] / n) / (ac_a * ac_b).sqrt();
            if !ac.is_finite() || ac.abs() > 1. + 1e-8 {
                return None;
            }
            ac.clamp(-1., 1.)
        };
        let rho = raw.clamp(-1., 1.).min(ac_rho);
        minimum = minimum.min(rho);
        sum += rho;
        active += 1;
    }
    Some(Match {
        minimum,
        mean: if active == 0 { 1. } else { sum / active as f64 },
        quiet: active == 0,
    })
}
fn cmp_match(a: Match, b: Match) -> Ordering {
    b.minimum
        .total_cmp(&a.minimum)
        .then_with(|| b.mean.total_cmp(&a.mean))
}
fn cmp_candidate(a: (usize, Match), b: (usize, Match), nom: usize) -> Ordering {
    cmp_match(a.1, b.1).then_with(|| (a.0.abs_diff(nom), a.0).cmp(&(b.0.abs_diff(nom), b.0)))
}
#[derive(Clone)]
struct PathState {
    positions: Vec<usize>,
    minimum: f64,
    sum: f64,
    distance: u64,
}
fn cmp_path(a: &PathState, b: &PathState) -> Ordering {
    b.minimum
        .total_cmp(&a.minimum)
        .then_with(|| b.sum.total_cmp(&a.sum))
        .then_with(|| a.distance.cmp(&b.distance))
        .then_with(|| a.positions.cmp(&b.positions))
}
fn keep(states: &mut Vec<PathState>, v: PathState) {
    // Future candidate overlap depends only on the last grain position.
    // Keep the stronger path for a duplicate endpoint, then the best
    // deterministic bounded beam, so no independent microphone can drift.
    if let Some(i) = states
        .iter()
        .position(|p| p.positions.last() == v.positions.last())
    {
        if cmp_path(&v, &states[i]) == Ordering::Less {
            states[i] = v;
        }
    } else {
        states.push(v);
    }
    states.sort_by(cmp_path);
    states.truncate(BEAM);
}
fn nominal(output: usize, anchor_out: usize, anchor_source: usize) -> usize {
    (output * anchor_source + anchor_out / 2) / anchor_out
}
fn candidate_range(
    prev: usize,
    previous: usize,
    current: usize,
    next: usize,
    nom: usize,
    anchor: usize,
    remaining_min: usize,
    source: usize,
) -> Option<(usize, usize)> {
    let lo = nom.saturating_sub(TOL).max(prev + previous / 4);
    let hi = nom
        .checked_add(TOL)?
        .min(prev + 2 * previous)
        .min(source.checked_sub(current + next)?)
        .min(anchor.checked_sub(remaining_min)?);
    (lo <= hi).then_some((lo, hi))
}
fn search(
    x: &[Sample],
    template: usize,
    range: (usize, usize),
    nom: usize,
    len: usize,
    nc: usize,
    min: f64,
) -> Vec<(usize, Match)> {
    let (lo, hi) = range;
    let mut coarse = vec![];
    for p in lo..=hi {
        if let Some(m) = overlap_score(x, template, p, len, nc, COARSE_STRIDE) {
            let v = (p, m);
            let i = coarse
                .iter()
                .position(|&old| cmp_candidate(v, old, nom) == Ordering::Less)
                .unwrap_or(coarse.len());
            if i < COARSE_KEEP {
                coarse.insert(i, v);
                coarse.truncate(COARSE_KEEP);
            }
        }
    }
    let mut candidates = BTreeSet::new();
    for (p, _) in coarse {
        for j in p.saturating_sub(2).max(lo)..=p.saturating_add(2).min(hi) {
            candidates.insert(j);
        }
    }
    candidates.insert(nom.clamp(lo, hi));
    candidates.insert(template.clamp(lo, hi));
    let mut out = vec![];
    for p in candidates {
        if let Some(m) = overlap_score(x, template, p, len, nc, 1) {
            if m.minimum >= min {
                out.push((p, m));
            }
        }
    }
    out.sort_by(|&a, &b| cmp_candidate(a, b, nom));
    out.truncate(COARSE_KEEP);
    out
}
#[derive(Serialize)]
struct Grain {
    output_start_sample: usize,
    output_frames: usize,
    source_start_sample: usize,
    nominal_source_start_sample: usize,
    role: &'static str,
    overlap: Option<Match>,
}
struct Elastic {
    samples: Vec<Out>,
    grains: Vec<Grain>,
    minimum: f64,
    exact_endpoint_frames: usize,
}
fn elastic(x: &[Sample], target: usize, nc: usize, min: f64, w: &Wsola) -> Result<Elastic, String> {
    transient_gate(x, nc)?;
    let lengths = hops(target);
    let k = lengths.len();
    if k < 4 || w.hop() != HOP || w.tolerance() != TOL || lengths.iter().any(|&n| n == 0 || n > HOP)
    {
        return Err("elastic conform FilmCraft hop geometry or exact span profile differs".into());
    }
    // Account for the per-span derived buffer and bounded candidate/path
    // beam in addition to the caller's complete source and target arrays.
    crate::audio::reserve_audio(target * 16 + k * BEAM * 256 + 65536).map_err(|e| e.to_string())?;
    let pen = k - 2;
    let anchor_source = x
        .len()
        .checked_sub(lengths[pen] + lengths[k - 1])
        .ok_or("elastic conform insufficient physical endpoint handles")?;
    let anchor_out = target - lengths[pen] - lengths[k - 1];
    let mut beam = vec![PathState {
        positions: vec![0],
        minimum: 1.,
        sum: 0.,
        distance: 0,
    }];
    let mut written = lengths[0];
    for i in 1..=pen {
        crate::guard::check();
        let nom = nominal(written, anchor_out, anchor_source);
        let mut next = vec![];
        let remaining_min = lengths[i..pen].iter().map(|v| v / 4).sum::<usize>();
        for prior in &beam {
            let prev = *prior.positions.last().unwrap();
            let template = prev + lengths[i - 1];
            let candidates = if i == pen {
                if anchor_source < prev + lengths[i - 1] / 4
                    || anchor_source > prev + 2 * lengths[i - 1]
                {
                    vec![]
                } else {
                    overlap_score(x, template, anchor_source, lengths[i], nc, 1)
                        .filter(|m| m.minimum >= min)
                        .map(|m| vec![(anchor_source, m)])
                        .unwrap_or_default()
                }
            } else if let Some(range) = candidate_range(
                prev,
                lengths[i - 1],
                lengths[i],
                lengths[i + 1],
                nom,
                anchor_source,
                remaining_min,
                x.len(),
            ) {
                search(x, template, range, nom, lengths[i], nc, min)
            } else {
                vec![]
            };
            for (p, m) in candidates {
                let mut positions = prior.positions.clone();
                positions.push(p);
                keep(
                    &mut next,
                    PathState {
                        positions,
                        minimum: prior.minimum.min(m.minimum),
                        sum: prior.sum + m.minimum,
                        distance: prior.distance + p.abs_diff(nom) as u64,
                    },
                );
            }
        }
        if next.is_empty() {
            return Err(format!(
                "elastic conform {} has no sufficiently coherent shared microphone overlap at exact output sample {written}; review anchor or isolate as a protected copy",
                if i == pen {
                    "fixed endpoint anchor"
                } else {
                    "bounded forward grain"
                }
            ));
        }
        beam = next;
        written += lengths[i];
    }
    let mut path = beam.remove(0);
    path.positions.push(x.len() - lengths[k - 1]);
    if path.positions.len() != k
        || path.positions[pen] != anchor_source
        || path.positions[k - 1] + lengths[k - 1] != x.len()
    {
        return Err("elastic conform exact endpoint path invariant failed".into());
    }
    let mut output = Vec::with_capacity(target);
    let mut report = vec![];
    let mut u = 0usize;
    let mut minimum = 1f64;
    for i in 0..k {
        let pos = path.positions[i];
        let n = lengths[i];
        let match_at = if i == 0 || i == k - 1 {
            None
        } else {
            let prev = path.positions[i - 1] + lengths[i - 1];
            let a = overlap_score(x, prev, pos, n, nc, 1)
                .filter(|m| m.minimum >= min)
                .ok_or("elastic conform selected path actual full overlap failed")?;
            minimum = minimum.min(a.minimum);
            Some(a)
        };
        if i == 0 || i == k - 1 {
            output.extend(x[pos..pos + n].iter().copied().map(lift));
        } else {
            let prev = path.positions[i - 1] + lengths[i - 1];
            // Adapt the same audited FilmCraft sin² rise to the exact
            // near-equal hop lengths; no rounded output boundary. At 720
            // samples the actual vendored window is used verbatim.
            for j in 0..n {
                let a = x[prev + j];
                let b = x[pos + j];
                let rise = if n == HOP {
                    w.rise(j)
                } else {
                    (std::f64::consts::FRAC_PI_2 * (j as f64 + 0.5) / n as f64)
                        .sin()
                        .powi(2) as f32
                } as f64;
                output.push(std::array::from_fn(|ch| {
                    if a[ch] == b[ch] {
                        lift(a)[ch]
                    } else {
                        ((a[ch] as f64 * (1. - rise) + b[ch] as f64 * rise) / SCALE) as f32
                    }
                }));
            }
        }
        report.push(Grain {
            output_start_sample: u,
            output_frames: n,
            source_start_sample: pos,
            nominal_source_start_sample: if i == k - 1 {
                pos
            } else {
                nominal(u, anchor_out, anchor_source)
            },
            role: if i == 0 {
                "exact_start"
            } else if i == k - 1 {
                "exact_end"
            } else if i == pen {
                "fixed_endpoint_anchor"
            } else {
                "shared_elastic"
            },
            overlap: match_at,
        });
        u += n;
    }
    let first = lengths[0];
    let last = lengths[k - 1];
    if output.len() != target
        || output[..first]
            .iter()
            .copied()
            .ne(x[..first].iter().copied().map(lift))
        || output[target - last..]
            .iter()
            .copied()
            .ne(x[x.len() - last..].iter().copied().map(lift))
        || output.iter().flatten().any(|v| !v.is_finite())
    {
        return Err("elastic conform actual protected endpoint words or extent differs".into());
    }
    Ok(Elastic {
        samples: output,
        grains: report,
        minimum,
        exact_endpoint_frames: first + last,
    })
}
fn assemble(x: &[Sample], q: &Request, e: &Extent) -> Result<(Vec<Out>, Vec<Value>), String> {
    let w = Wsola::new(RATE);
    let mut output = Vec::with_capacity(e.target);
    let mut reports = vec![];
    let mut src = 0usize;
    for span in &q.spans {
        crate::guard::check();
        let at = output.len();
        let original = &x[src..src + span.source_frames];
        let mut common = json!({"mode":span.mode,"source_start_sample":q.source_start_sample+src as u64,"source_frames":span.source_frames,"target_start_sample":at,"target_bwf_time_reference":q.target_bwf_time_reference+at as u64,"target_frames":span.target_frames,"target_over_source_ratio":span.target_frames as f64/span.source_frames as f64});
        match span.mode {
            Mode::Copy => {
                output.extend(original.iter().copied().map(lift));
                common["exact_copy_frames"] = json!(span.source_frames);
                common["minimum_overlap_correlation"] = Value::Null;
            }
            Mode::Elastic => {
                let a = elastic(
                    original,
                    span.target_frames,
                    e.mics.len(),
                    q.min_overlap_correlation,
                    &w,
                )?;
                output.extend(a.samples);
                common["exact_copy_frames"] = json!(a.exact_endpoint_frames);
                common["minimum_overlap_correlation"] = json!(a.minimum);
                common["grains"] = json!(a.grains);
            }
        }
        reports.push(common);
        src += span.source_frames;
    }
    if src != e.source || output.len() != e.target {
        return Err("elastic conform exact complete source/target anchors differ".into());
    }
    // Independently check every span join retains the actual contiguous
    // native boundary words (protected copy or exact elastic endpoint).
    let (mut a, mut b) = (0usize, 0usize);
    for span in &q.spans {
        if output[b] != lift(x[a])
            || output[b + span.target_frames - 1] != lift(x[a + span.source_frames - 1])
        {
            return Err(
                "elastic conform exact copied source/target anchor boundary words differ".into(),
            );
        }
        a += span.source_frames;
        b += span.target_frames;
    }
    Ok((output, reports))
}
fn mono_header(frames: usize, reference: u64) -> Result<Vec<u8>, String> {
    let mut fmt = vec![];
    for v in [3u16, 1] {
        fmt.extend(v.to_le_bytes());
    }
    fmt.extend(RATE.to_le_bytes());
    fmt.extend((RATE * 4).to_le_bytes());
    for v in [4u16, 32, 0] {
        fmt.extend(v.to_le_bytes());
    }
    let mut bext = vec![0u8; 602];
    let name = b"Kimo derived elastic performance timing, not acquisition clock";
    bext[..name.len()].copy_from_slice(name);
    bext[256..260].copy_from_slice(b"Kimo");
    bext[338..346].copy_from_slice(&reference.to_le_bytes());
    let mut h = b"RIFF\0\0\0\0WAVE".to_vec();
    chunk(&mut h, b"fmt ", &fmt)?;
    chunk(&mut h, b"bext", &bext)?;
    chunk(&mut h, b"fact", &(frames as u32).to_le_bytes())?;
    let bytes =
        u32::try_from(frames * 4).map_err(|_| "elastic conform output RIFF extent overflow")?;
    h.extend(b"data");
    h.extend(bytes.to_le_bytes());
    let n = (h.len() as u32 - 8)
        .checked_add(bytes)
        .ok_or("elastic conform RIFF size overflow")?;
    h[4..8].copy_from_slice(&n.to_le_bytes());
    Ok(h)
}
fn write_output(
    root: &Path,
    m: &Mic,
    declared: &Value,
    out: &[Out],
    ch: usize,
    reference: u64,
) -> Result<Value, String> {
    let file = format!("performance-mic-{:02}.wav", m.interleave_index);
    let path = root.join(&file);
    let header = mono_header(out.len(), reference)?;
    let mut f = BufWriter::with_capacity(
        BLOCK,
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(io)?,
    );
    f.write_all(&header).map_err(io)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; FRAME_BLOCK * 4];
    let mut peak = 0f64;
    for rows in out.chunks(FRAME_BLOCK) {
        crate::guard::check();
        let b = &mut buffer[..rows.len() * 4];
        for (v, row) in b.chunks_exact_mut(4).zip(rows) {
            let x = row[ch];
            if !x.is_finite() {
                return Err("elastic conform output nonfinite FLOAT32".into());
            }
            peak = peak.max(x.abs() as f64);
            v.copy_from_slice(&x.to_le_bytes());
        }
        f.write_all(b).map_err(io)?;
        hash.update(b);
    }
    f.flush().map_err(io)?;
    f.get_ref().sync_all().map_err(io)?;
    drop(f);
    let (mut f, st) = guarded_input(&path)?;
    if st.0 != header.len() as u64 + out.len() as u64 * 4 {
        return Err("elastic conform actual reopened file size differs".into());
    }
    let mut head = vec![0u8; header.len()];
    f.read_exact(&mut head).map_err(io)?;
    if head != header {
        return Err("elastic conform reopened BWF header/clock differs".into());
    }
    let mut whole = Sha256::new();
    whole.update(&head);
    let mut payload = Sha256::new();
    for rows in out.chunks(FRAME_BLOCK) {
        crate::guard::check();
        let b = &mut buffer[..rows.len() * 4];
        f.read_exact(b).map_err(io)?;
        whole.update(b);
        payload.update(b);
        for (a, row) in b.chunks_exact(4).zip(rows) {
            if a != row[ch].to_le_bytes() {
                return Err(
                    "elastic conform actual reopened native FLOAT32 sample word differs".into(),
                );
            }
        }
    }
    let pcm = payload.finish_hex();
    if pcm != hash.finish_hex() || f.read(&mut [0]).map_err(io)? != 0 || !unchanged(&f, &path, st)?
    {
        return Err("elastic conform reopened native PCM identity differs".into());
    }
    Ok(
        json!({"file":file,"file_sha256":whole.finish_hex(),"file_bytes":st.0,"data_sha256":pcm,"data_bytes":out.len()*4,"header_sha256":sha256_hex(&header),"encoding":"float32","sample_rate":RATE,"sample_frames":out.len(),"source_mic":m,"source_declared_track":declared,"target_bwf_time_reference":reference,"actual_sample_peak_linear":peak,"actual_words_verified":true}),
    )
}
fn run(_s: &mut Session, a: &Value) -> Result<Value, String> {
    let q: Request = serde_json::from_value(a.clone())
        .map_err(|e| format!("invalid reviewed elastic conform request: {e}"))?;
    let e = validate(&q)?;
    let want = q.expected_sha256.as_str();
    if want.len() != 64
        || !want
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("elastic conform complete reviewed source SHA256 required".into());
    }
    let source = Path::new(&q.source_path);
    if !source.is_absolute() {
        return Err("elastic conform absolute reviewed local BWF path required".into());
    }
    stamp(&fs::symlink_metadata(source).map_err(io)?)?;
    let name = source
        .file_name()
        .and_then(|v| v.to_str())
        .filter(|v| !v.is_empty() && v.len() <= 1024 && !v.chars().any(char::is_control))
        .ok_or("elastic conform invalid source basename")?;
    let canonical = fs::canonicalize(source).map_err(io)?;
    let dest = publish::destination(&q.dest_dir)?;
    if canonical.starts_with(&dest) {
        return Err("elastic conform destination overlaps reviewed source".into());
    }
    let mut stage = ReviewedStage::new(
        dest.parent()
            .ok_or("elastic conform destination parent missing")?,
    )?;
    let snap = stage.0.join("reviewed-performance-source.wav");
    let bytes = copy_hash(source, Some(&snap), want, None)?;
    let r = wire::scan(
        &snap,
        Some(wire::Crop {
            start: q.source_start_sample,
            count: e.source as u64,
        }),
    )
    .map_err(|e| format!("elastic conform actual native source span invalid: {e}"))?;
    confirm(&r, Some(want))?;
    if r.bytes != bytes || r.format.rate != RATE || !r.blocked.is_empty() {
        return Err("elastic conform requires supported actual native PCM24/48 kHz BWF without opaque source metadata".into());
    }
    if r.bext
        .reference
        .checked_add(q.source_start_sample)
        .and_then(|v| v.checked_add(e.source as u64))
        .is_none_or(|v| v > wire::day(RATE))
    {
        return Err("elastic conform original recording source extent crosses native day".into());
    }
    let meta = read_meta(&r)?
        .ok_or("elastic conform requires actual complete physical and recorder iXML identities")?;
    if !meta.blocked.is_empty() {
        return Err("elastic conform refuses contradictory or unsupported source iXML".into());
    }
    let tracks = meta.report["tracks"]
        .as_array()
        .ok_or("elastic conform actual declared iXML track map missing")?;
    let mut declared = vec![];
    for m in &e.mics {
        let v = tracks
            .iter()
            .find(|v| v["interleave_index"] == m.interleave_index)
            .ok_or("elastic conform actual physical iXML column missing")?;
        if m.interleave_index > r.format.channels as u32
            || v["channel_index"] != m.recorder_channel_index
        {
            return Err(
                "elastic conform reviewed recorder identity differs from actual physical iXML"
                    .into(),
            );
        }
        declared.push(v);
    }
    let samples = read_source(&snap, &r, &q, &e)?;
    let (out, spans) = assemble(&samples, &q, &e)?;
    let mut outputs = vec![];
    for (i, m) in e.mics.iter().enumerate() {
        outputs.push(write_output(
            &stage.0,
            m,
            declared[i],
            &out,
            i,
            q.target_bwf_time_reference,
        )?);
    }
    let mut manifest = json!({"schema":"kimo.verified-native-elastic-performance.1","source_filename":name,"source":report(&r,Some(&meta)),
      "source_start_sample":q.source_start_sample,"source_frames":e.source,"source_bwf_time_reference":r.bext.reference+q.source_start_sample,"source_support_pcm24_sha256":r.selected_hash,
      "selected_microphones":e.mics,"target_bwf_time_reference":q.target_bwf_time_reference,"target_frames":e.target,"sample_rate":RATE,"spans":spans,"outputs":outputs});
    manifest.as_object_mut().unwrap().extend(json!({"algorithm":"FilmCraft raised-cosine waveform similarity overlap-add, deterministic bounded common microphone beam, fixed exact copied first and last hops and anchored penultimate grain, per-microphone full-rate raw/AC coherence and DC continuity gates with protected hard transients",
      "pitch_transpose_factor":1,"source_retimed_at_elastic_spans_only":true,"min_overlap_correlation":q.min_overlap_correlation,"max_estimated_correlation_work":e.work,
      "source_acquisition_clock_preserved_in_manifest":true,"derived_bwf_clock":"explicit caller reviewed target record clock, not acquisition clock","derived_ixml_written":false,
      "automatic_lip_sync_claimed":false,"normalization_applied":false,"actual_words_verified":true,"source_unchanged":true,"project_changed":false}).as_object().unwrap().clone());
    let raw = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let sh = write_exact(&stage.0.join("manifest.json"), &raw)?;
    copy_hash(&snap, None, want, Some(bytes))?;
    fs::remove_file(&snap).map_err(io)?;
    copy_hash(source, None, want, Some(bytes))
        .map_err(|e| format!("reviewed elastic conform source changed: {e}"))?;
    if fs::canonicalize(source).map_err(io)? != canonical {
        return Err("reviewed elastic conform source path identity changed".into());
    }
    stage.finish(&dest, &outputs, &sh, raw.len() as u64)?;
    Ok(crate::buildinfo::stamp(
        json!({"directory":dest,"manifest":dest.join("manifest.json"),"manifest_sha256":sh,"outputs":outputs,"target_frames":e.target,"target_bwf_time_reference":q.target_bwf_time_reference,"actual_words_verified":true,"source_unchanged":true,"project_changed":false}),
    ))
}
pub(super) fn command() -> Command {
    let mic = json!({"type":"object","additionalProperties":false,"required":["interleave_index","recorder_channel_index"],"properties":{"interleave_index":{"type":"integer","minimum":1,"maximum":8},"recorder_channel_index":{"type":"integer","minimum":1}}});
    let span = json!({"type":"object","additionalProperties":false,"required":["mode","source_frames","target_frames"],"properties":{"mode":{"enum":["copy","elastic"]},"source_frames":{"type":"integer","minimum":1,"maximum":MAX_TOTAL},"target_frames":{"type":"integer","minimum":1,"maximum":MAX_TOTAL}}});
    let mut schema = obj(
        vec![
            (
                "source_path",
                s("absolute reviewed native 48 kHz PCM24 BWF recording"),
            ),
            (
                "expected_sha256",
                json!({"type":"string","pattern":"^[a-f0-9]{64}$"}),
            ),
            (
                "dest_dir",
                s("new protected/elastic performance conform package"),
            ),
            ("source_start_sample", json!({"type":"integer","minimum":0})),
            (
                "target_bwf_time_reference",
                json!({"oneOf":[{"type":"integer","minimum":0,"maximum":4147199999u64},{"type":"string","pattern":"^[0-9]{1,10}$"}]}),
            ),
            (
                "microphones",
                json!({"type":"array","minItems":1,"maxItems":4,"items":mic}),
            ),
            (
                "spans",
                json!({"type":"array","minItems":2,"maxItems":16,"items":span}),
            ),
            (
                "min_overlap_correlation",
                json!({"type":"number","minimum":0.70,"maximum":0.99}),
            ),
        ],
        &[
            "source_path",
            "expected_sha256",
            "dest_dir",
            "source_start_sample",
            "target_bwf_time_reference",
            "microphones",
            "spans",
            "min_overlap_correlation",
        ],
    );
    schema["additionalProperties"] = json!(false);
    Command {
        name: "conform_verified_native_elastic_performance",
        mutates: false,
        run,
        schema,
        description: "Conform reviewed ADR/dialogue/technical Foley performance timing on exact native sample anchors. Physically identified 48 kHz PCM24 BWF microphones, explicit ordered protected-copy and bounded pitch-preserving elastic spans with exact target record clock. Common endpoint-constrained FilmCraft WSOLA grain path, actual full-rate per-microphone coherence and hard-transient refusal, exact copied islands and boundary sample words, no hidden gain or resampling. Creates verified derived mono FLOAT32 BWFs and original-source/actual grain manifest, atomic create-only. No automatic lip sync, word inference or universal transient recovery.",
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_hop_partition_preserves_arbitrary_output_extent() {
        for n in [2880, 2881, 3401, 14407] {
            let h = hops(n);
            assert_eq!(h.iter().sum::<usize>(), n);
            assert!(h.iter().all(|v| *v <= HOP && *v >= HOP / 2));
        }
    }
    #[test]
    fn actual_shared_microphone_score_rejects_opposite_phase_even_if_dominant_mic_matches() {
        let mut x = vec![[0; 4]; 128];
        for i in 0..64 {
            let v = if i % 2 == 0 { 100000 } else { -100000 };
            x[i] = [v, v / 2, 0, 0];
            x[i + 64] = [v, -v / 2, 0, 0];
        }
        let s = overlap_score(&x, 0, 64, 64, 2, 1).unwrap();
        assert!((s.minimum + 1.).abs() < 1e-12);
        assert!(!s.quiet);
        assert!(s.mean.abs() < 1e-12);
    }
    #[test]
    fn dc_bias_cannot_mask_reversed_audible_waveform_or_dc_discontinuity() {
        let mut x = vec![[0; 4]; 128];
        for i in 0..64 {
            let v = if i % 2 == 0 { 80000 } else { -80000 };
            x[i] = [400000 + v, 0, 0, 0];
            x[i + 64] = [400000 - v, 0, 0, 0];
        }
        // Raw cosine is about .923; centered real AC phase is exactly -1.
        assert!((overlap_score(&x, 0, 64, 64, 1, 1).unwrap().minimum + 1.).abs() < 1e-12);
        for v in &mut x[..64] {
            v[0] = 400000;
        }
        for v in &mut x[64..] {
            v[0] = 400000;
        }
        assert_eq!(overlap_score(&x, 0, 64, 64, 1, 1).unwrap().minimum, 1.);
        for v in &mut x[64..] {
            v[0] = 410000;
        }
        assert!(overlap_score(&x, 0, 64, 64, 1, 1).is_none());
    }
}
