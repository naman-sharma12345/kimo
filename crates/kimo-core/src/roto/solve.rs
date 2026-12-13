//! A solve always starts at an authored shape. Generated keys are disposable,
//! tagged separately from the artist's anchors and replaceable by range.
use super::surface::{self, Image, Observation, Tracker};
use crate::{
    commands::Session,
    masks::{MaskLayer, PathKey, PathPt},
    robust_est::Model,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sample {
    pub t: f64,
    pub confidence: f64,
    pub features: usize,
    pub inliers: usize,
    pub rms_px: Option<f64>,
    pub disagreement_px: Option<f64>,
    pub recovered: bool,
    pub predicted: bool,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub motion: Model,
    pub features: usize,
    pub search: usize,
    pub flex: f64,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            motion: Model::Similarity,
            features: 80,
            search: 40,
            flex: 0.65,
        }
    }
}

pub struct Solution {
    pub keys: Vec<PathKey>,
    pub measurements: Vec<Sample>,
}

fn mix(a: &[PathPt], b: &[PathPt], k: f64) -> Vec<PathPt> {
    let v = |a: f64, b: f64| a + (b - a) * k;
    a.iter()
        .zip(b)
        .map(|(a, b)| PathPt {
            x: v(a.x, b.x),
            y: v(a.y, b.y),
            ix: v(a.ix, b.ix),
            iy: v(a.iy, b.iy),
            ox: v(a.ox, b.ox),
            oy: v(a.oy, b.oy),
            f: v(a.f, b.f),
            fi: v(a.fi, b.fi),
            fo: v(a.fo, b.fo),
        })
        .collect()
}

fn sample(t: f64, o: &Observation) -> Sample {
    Sample {
        t,
        confidence: o.confidence,
        features: o.features,
        inliers: o.inliers,
        rms_px: o.measured.then_some(o.rms),
        disagreement_px: None,
        recovered: o.recovered,
        predicted: !o.measured,
    }
}

fn fuse(
    a: Observation,
    b: Observation,
    u: f64,
    t: f64,
    w: usize,
    h: usize,
) -> (Vec<PathPt>, Sample) {
    let x = (1. - u) * a.confidence.powi(2);
    let y = u * b.confidence.powi(2);
    let mut stat = sample(t, if y > x { &b } else { &a });
    stat.recovered = a.recovered || b.recovered;
    if !a.measured || !b.measured {
        if b.measured {
            return (b.points, stat);
        }
        return (a.points, stat);
    }
    let mut distances: Vec<_> = a
        .points
        .iter()
        .zip(&b.points)
        .map(|(p, q)| ((p.x - q.x) * w as f64).hypot((p.y - q.y) * h as f64))
        .collect();
    distances.sort_by(f64::total_cmp);
    let delta = distances[distances.len() / 2];
    let tolerance = (0.003 * (w as f64).hypot(h as f64)).max(1.5);
    stat.disagreement_px = Some(delta);
    stat.confidence =
        ((1. - u) * a.confidence + u * b.confidence) / (1. + (delta / tolerance).powi(2));
    // A grossly inconsistent pair is a correction request, not two subjects
    // to average into a plausible-looking but misplaced outline.
    if delta > tolerance * 3.
        && a.confidence.min(b.confidence) > 0.5 * a.confidence.max(b.confidence)
    {
        stat.predicted = true;
        return (a.points, stat);
    }
    let points = mix(&a.points, &b.points, y / (x + y).max(1e-12));
    if !surface::valid(&a.points, &points, w, h) {
        stat.predicted = true;
        stat.confidence = 0.;
    }
    (points, stat)
}

/// Solve an inclusive, zero-based frame interval. The callback supplies
/// one row-major image at a time in 0..255 gray. No whole-shot image buffer.
pub fn solve_frames(
    mut read: impl FnMut(usize) -> Result<Vec<f32>, String>,
    w: usize,
    h: usize,
    fps: f64,
    first: usize,
    last: usize,
    anchors: &[PathKey],
    opts: &Options,
) -> Result<Solution, String> {
    if first > last || last == usize::MAX || !fps.is_finite() || fps <= 0. || anchors.is_empty() {
        return Err("invalid solve interval, fps or empty anchors".into());
    }
    if !(8..=512).contains(&opts.features)
        || !(5..=256).contains(&opts.search)
        || !(0.0..=1.).contains(&opts.flex)
    {
        return Err("expected features 8..512, search 5..256 and flex 0..1".into());
    }
    let count = anchors[0].points.len();
    if count < 3 || count > 4096 {
        return Err("closed path needs 3..4096 control points".into());
    }
    let mut keys = Vec::new();
    let mut prev = None;
    for k in anchors {
        let frame = (k.t * fps).round() as usize;
        if !k.t.is_finite()
            || k.t < 0.
            || frame < first
            || frame > last
            || prev.is_some_and(|p| frame <= p)
        {
            return Err(
                "anchors must occupy distinct increasing frames within the solve interval".into(),
            );
        }
        if k.points.len() != count || !surface::valid(&k.points, &k.points, w, h) {
            return Err("anchor shapes need matching finite control points".into());
        }
        keys.push((frame, k));
        prev = Some(frame);
    }
    let bytes = (last - first + 1)
        .checked_mul(count)
        .and_then(|n| n.checked_mul(3 * std::mem::size_of::<PathPt>()))
        .ok_or("solve size overflow")?;
    crate::guard::reserve(bytes);
    let mut out = Solution {
        keys: Vec::new(),
        measurements: Vec::new(),
    };
    let mut image = |i| {
        crate::guard::check();
        Image::new(read(i)?, w, h)
    };
    let tracker =
        |img, k: &PathKey| Tracker::new(img, k.points.clone(), opts.motion, opts.features);
    let mut push = |frame: usize, points: Vec<PathPt>, s: Sample| {
        out.keys.push(PathKey {
            t: frame as f64 / fps,
            points,
            hold: false,
        });
        out.measurements.push(s);
    };
    // Outside the anchor span only one reference is available. Bridge
    // temporary losses after recovery, but keep them marked for review.
    let (left, right) = (keys[0], keys[keys.len() - 1]);
    for (anchor, end, backward) in [(left, first, true), (right, last, false)] {
        let (start, k) = anchor;
        if start == end || (k.hold && !backward) {
            continue;
        }
        let mut tr = tracker(image(start)?, k);
        let mut pending = Vec::new();
        let mut good = k.points.clone();
        for d in 1..=start.abs_diff(end) {
            let i = if backward { start - d } else { start + d };
            let o = tr.advance(&image(i)?, opts.search, opts.flex);
            let stat = sample(i as f64 / fps, &o);
            if !o.measured {
                pending.push((i, o.points, stat));
                continue;
            }
            let len = pending.len() + 1;
            for (j, (f, _, s)) in pending.drain(..).enumerate() {
                push(f, mix(&good, &o.points, (j + 1) as f64 / len as f64), s);
            }
            good = o.points.clone();
            push(i, o.points, stat);
        }
        for (i, points, s) in pending {
            push(i, points, s);
        }
    }
    for pair in keys.windows(2) {
        let ((a, ka), (b, kb)) = (pair[0], pair[1]);
        if ka.hold || b - a <= 1 {
            continue;
        }
        let mut forward = Vec::new();
        {
            let mut tr = tracker(image(a)?, ka);
            for i in a + 1..b {
                forward.push(tr.advance(&image(i)?, opts.search, opts.flex));
            }
        }
        let mut tr = tracker(image(b)?, kb);
        let mut pending = Vec::new();
        let mut good = kb.points.clone();
        for i in (a + 1..b).rev() {
            let right = tr.advance(&image(i)?, opts.search, opts.flex);
            let (points, s) = fuse(
                forward.pop().unwrap(),
                right,
                (i - a) as f64 / (b - a) as f64,
                i as f64 / fps,
                w,
                h,
            );
            if s.predicted {
                pending.push((i, s));
                continue;
            }
            let n = pending.len() + 1;
            for (j, (f, stat)) in pending.drain(..).enumerate() {
                push(f, mix(&good, &points, (j + 1) as f64 / n as f64), stat);
            }
            good = points.clone();
            push(i, points, s);
        }
        let n = pending.len() + 1;
        for (j, (f, s)) in pending.drain(..).enumerate() {
            push(f, mix(&good, &ka.points, (j + 1) as f64 / n as f64), s);
        }
    }
    out.keys.sort_by(|a, b| a.t.total_cmp(&b.t));
    out.measurements.sort_by(|a, b| a.t.total_cmp(&b.t));
    Ok(out)
}

fn summary(samples: &[Sample], fps: f64, threshold: f64) -> Value {
    let mut ranges = Vec::new();
    let mut i = 0;
    while i < samples.len() {
        let needs = |s: &Sample| s.predicted || s.confidence < threshold;
        if !needs(&samples[i]) {
            i += 1;
            continue;
        }
        let start = i;
        let mut worst = i;
        i += 1;
        while i < samples.len()
            && needs(&samples[i])
            && (samples[i].t - samples[i - 1].t) * fps < 1.5
        {
            if samples[i].confidence < samples[worst].confidence {
                worst = i;
            }
            i += 1;
        }
        // For a run of equally unsupported frames, correct the middle first.
        if samples[start..i].iter().all(|s| s.predicted) {
            worst = (start + i - 1) / 2;
        }
        ranges.push(
            json!({"start":samples[start].t,"end":samples[i-1].t,"suggested_key":samples[worst].t,
            "confidence":samples[worst].confidence,"frames":i-start}),
        );
    }
    json!({"frames":samples.len(),"predicted_frames":samples.iter().filter(|s|s.predicted).count(),
        "recovered_frames":samples.iter().filter(|s|s.recovered).count(),
        "mean_confidence":samples.iter().map(|s|s.confidence).sum::<f64>()/samples.len().max(1) as f64,
        "review_ranges":ranges})
}

fn id<'a>(a: &'a Value, key: &str) -> Result<&'a str, String> {
    a.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing {key}"))
}
fn number(a: &Value, key: &str, default: f64, lo: f64, hi: f64) -> Result<f64, String> {
    match a.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_f64()
            .filter(|x| (lo..=hi).contains(x))
            .ok_or_else(|| format!("{key} must be in {lo}..{hi}")),
    }
}
fn layer<'a>(
    ss: &'a Session,
    a: &Value,
) -> Result<(&'a crate::model::Clip, &'a MaskLayer), String> {
    let cid = id(a, "clip_id")?;
    let mid = id(a, "mask_id")?;
    let c = ss.project.find_clip(cid).ok_or("no such clip")?;
    let l = c
        .mask
        .as_ref()
        .and_then(|m| m.layers.iter().find(|l| l.id == mid))
        .ok_or("no such mask")?;
    if l.kind != "path" || !l.closed {
        return Err("roto_solve needs a closed path mask".into());
    }
    Ok((c, l))
}

pub(crate) fn review(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let (_, l) = layer(ss, a)?;
    let mut result = summary(
        &l.solve,
        ss.project.fps,
        number(a, "threshold", 0.45, 0., 1.)?,
    );
    if a.get("details").and_then(Value::as_bool) == Some(true) {
        result["samples"] = json!(l.solve);
    }
    Ok(result)
}

pub(crate) fn command(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let (c, l) = layer(ss, a)?;
    let p = &ss.project;
    let fps = p.fps;
    let n = crate::tracking::clip_frame_count(c.duration, fps);
    let index = |t: f64| (t * fps).round().max(0.) as usize;
    let first = index(number(a, "start", 0., 0., c.duration)?).min(n - 1);
    let last = index(number(a, "end", c.duration, 0., c.duration)?).min(n - 1);
    if first > last {
        return Err("end must not precede start".into());
    }
    let selected = |t: f64| t >= 0. && (first..=last).contains(&index(t));
    let baked = |t: f64| l.solve.binary_search_by(|s| s.t.total_cmp(&t)).is_ok();
    let mut path_keys: Vec<_> = l
        .path_keys
        .iter()
        .filter(|k| !selected(k.t) || !baked(k.t))
        .cloned()
        .collect();
    let mut samples: Vec<_> = l.solve.iter().filter(|s| !selected(s.t)).cloned().collect();
    let mut anchors: Vec<_> = path_keys
        .iter()
        .filter(|k| selected(k.t))
        .cloned()
        .collect();
    let clear = match a.get("clear") {
        None => false,
        Some(v) => v.as_bool().ok_or("clear must be boolean")?,
    };
    let mut result = json!({"frames":0,"cleared":l.solve.len()-samples.len()});
    if !clear {
        if !matches!(c.source, crate::model::Source::Media { .. }) {
            return Err("roto_solve requires a media clip".into());
        }
        let opts = Options {
            motion: Model::parse(a.get("motion").map_or(Ok("similarity"), |v| {
                v.as_str().ok_or("motion must be a string")
            })?)?,
            search: number(a, "search", 40., 5., 256.)?.round() as usize,
            features: number(a, "features", 80., 8., 512.)?.round() as usize,
            flex: number(a, "flex", 0.65, 0., 1.)?,
        };
        if anchors.is_empty() {
            if !path_keys.is_empty() && a.get("reference").is_none() {
                return Err(
                    "include an authored path key in the range or specify reference".into(),
                );
            }
            let f = index(number(a, "reference", first as f64 / fps, 0., c.duration)?).min(n - 1);
            if !(first..=last).contains(&f) {
                return Err("reference outside solve range".into());
            }
            let anchor = PathKey {
                t: f as f64 / fps,
                points: crate::masks::path_at(l, f as f64 / fps),
                hold: false,
            };
            anchors.push(anchor.clone());
            path_keys.push(anchor);
        } else if a.get("reference").is_some() {
            return Err("reference is only needed when the range contains no authored keys".into());
        }
        let mut cache = crate::render::Cache::new();
        let solved = solve_frames(
            |i| crate::tracking::clip_gray_pub(p, &mut cache, c, i),
            p.width as usize,
            p.height as usize,
            fps,
            first,
            last,
            &anchors,
            &opts,
        )?;
        result = summary(&solved.measurements, fps, 0.45);
        result["anchors"] = json!(anchors.len());
        result["motion"] = json!(opts.motion.name());
        path_keys.extend(solved.keys);
        samples.extend(solved.measurements);
    }
    path_keys.sort_by(|a, b| a.t.total_cmp(&b.t));
    samples.sort_by(|a, b| a.t.total_cmp(&b.t));
    let detail = a
        .get("detail")
        .map(|_| number(a, "detail", 0., 0., 64.))
        .transpose()?;
    let (cid, mid) = (c.id.clone(), l.id.clone());
    let target = ss
        .project
        .find_clip_mut(&cid)
        .and_then(|c| c.mask.as_mut())
        .and_then(|m| m.layers.iter_mut().find(|m| m.id == mid))
        .ok_or("missing solve target")?;
    target.path_keys = path_keys;
    target.solve = samples;
    if let Some(d) = detail {
        target
            .props
            .insert("edge_detail".into(), crate::keyframe::Prop::new(d));
    }
    result["mask_id"] = json!(mid);
    Ok(result)
}
