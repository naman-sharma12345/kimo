//! Full native ordinal plate turnover and exact detached record review.
//! Editorial timing/aperture/grade are evidence, never baked into raw plates.
use super::*;
use crate::{
    effects::{Frame, Params},
    keyframe::Prop,
    model::Effect,
};

const MAX_PLATES: usize = 2048;
const MAX_RECORD_FRAMES: usize = 20_000;
pub(crate) const MAX_HANDLES: usize = 1000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReviewRecipe {
    x: i32,
    y: i32,
    opacity: f64,
    grade: Option<BTreeMap<String, f64>>,
}
impl ReviewRecipe {
    fn from_clip(c: &Clip) -> Self {
        let get = |k: &str, d: f64| c.props.get(k).map_or(d, |p| p.base);
        Self {
            x: get("x", 0.) as i32,
            y: get("y", 0.) as i32,
            opacity: get("opacity", 1.),
            grade: c
                .effects
                .first()
                .map(|e| e.params.iter().map(|(k, v)| (k.clone(), v.base)).collect()),
        }
    }
    fn grade_params(&self, gamut: usize) -> Result<Option<Params>, String> {
        let Some(grade) = &self.grade else {
            return Ok(None);
        };
        let params = grade
            .iter()
            .map(|(k, &v)| (k.clone(), Prop::new(v)))
            .collect::<Params>();
        let e = Effect {
            id: "native_review_grade".into(),
            kind: "linear_grade".into(),
            params: params.clone(),
            strings: BTreeMap::from([("bound_linear_gamut".into(), gamut.to_string())]),
        };
        creative::grade(&e, gamut)?;
        Ok(Some(params))
    }
    fn validate(&self, canvas: [u32; 2], gamut: usize) -> Result<(), String> {
        if self.x.unsigned_abs() > canvas[0]
            || self.y.unsigned_abs() > canvas[1]
            || !(0. ..=1.).contains(&self.opacity)
            || (self.opacity > 0. && self.opacity as f32 == 0.)
        {
            return Err(
                "native plate review recipe has invalid integer translation or opacity".into(),
            );
        }
        self.grade_params(gamut)?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PhysicalFrame {
    pub plate_index: usize,
    pub plate_frame: i64,
    pub source_ordinal: usize,
    pub source_pts: i64,
    pub source_interval_end_pts: i64,
    pub native_words_sha256: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecordSample {
    pub record_frame: i64,
    // Decimal strings preserve the exact potentially large i128 rational.
    pub source_tick_num: String,
    pub source_tick_den: String,
    pub plate_index: usize,
    pub plate_frame: i64,
    pub source_ordinal: usize,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ledger {
    pub clip_id: String,
    pub track_id: String,
    pub asset_id: String,
    pub original_sha256: String,
    pub original_bytes: u64,
    pub native_binding_sha256: String,
    pub native_pixel_format: String,
    pub native_source_color: String,
    pub source_raster: [u32; 2],
    pub record_canvas: [u32; 2],
    pub source_time_base: [i64; 2],
    pub native_picture_count: usize,
    pub source_out_exclusive_pts: i64,
    pub record_rate: [i64; 2],
    pub record_interval: [i64; 2],
    pub working_gamut: usize,
    pub reference_white: f64,
    pub reformat: Option<Reformat>,
    pub review_recipe: ReviewRecipe,
    // Every physical ordinal in the visited source envelope, not just those
    // selected by the edited picture clock. Handles are unused neighbors.
    pub shot_native_envelope: [usize; 2],
    pub handles: [usize; 2],
    pub physical_frames: Vec<PhysicalFrame>,
    pub record_frame_map: Vec<RecordSample>,
}

fn rational(num: &str, den: &str) -> Result<(i128, i128), String> {
    let parse = |s: &str| -> Option<i128> {
        if s.is_empty()
            || s.len() > 38
            || !s.bytes().all(|b| b.is_ascii_digit())
            || (s.len() > 1 && s.starts_with('0'))
        {
            None
        } else {
            s.parse().ok()
        }
    };
    let n = parse(num).ok_or("plate source tick numerator must be canonical unsigned decimal")?;
    let d = parse(den)
        .filter(|d| *d > 0)
        .ok_or("plate source tick denominator must be positive canonical decimal")?;
    if gcd(n, d) != 1 {
        return Err("plate source tick coordinate is not reduced".into());
    }
    Ok((n, d))
}

impl Ledger {
    pub(crate) fn validate(&self) -> Result<(), String> {
        let [w, h] = self.source_raster;
        let [cw, ch] = self.record_canvas;
        let [tn, td] = self.source_time_base;
        let [rn, rd] = self.record_rate;
        let [start, end] = self.record_interval;
        if [&self.clip_id, &self.track_id, &self.asset_id]
            .iter()
            .any(|s| s.is_empty() || s.len() > 128)
            || !good_hash(&self.original_sha256)
            || !good_hash(&self.native_binding_sha256)
            || !(1..=MAX_BYTES).contains(&self.original_bytes)
            || !([w, h, cw, ch].iter().all(|x| (1..=4096).contains(x)))
            || w % 2 != 0
            || h % 2 != 0
            || !(1..=i32::MAX as i64).contains(&tn)
            || !(1..=1_000_000_000).contains(&td)
            || gcd(i128::from(tn), i128::from(td)) != 1
            || !(3..=MAX_NATIVE).contains(&self.native_picture_count)
            || self.source_out_exclusive_pts <= 0
            || i128::from(self.source_out_exclusive_pts) * i128::from(tn)
                > SOURCE_SECONDS * i128::from(td)
            || !matches!(self.working_gamut, 0 | 3)
            || !(1. ..=10000.).contains(&self.reference_white)
            || start < 0
            || end <= start
            || end > MAX_RECORD
            || end - start > MAX_RECORD_FRAMES as i64
        {
            return Err("native scene plate has invalid bounded identity, color, raster or source/record clock".into());
        }
        let rate = crate::ext::reel_edl::exact_rate(rn as f64 / rd as f64)?;
        if (rate.num, rate.den) != (rn, rd) {
            return Err("native scene plate requires canonical record rate".into());
        }
        let layout = Layout::parse(&self.native_pixel_format)?;
        let color = SourceColor::parse(&self.native_source_color)?;
        if color.hlg() && !layout.highbit() {
            return Err("native scene plate HLG source must have 10-bit layout".into());
        }
        if let Some(spec) = self.reformat {
            spec.validate(w, h)?;
            if spec.canvas != self.record_canvas {
                return Err("native scene plate aperture/canvas mismatch".into());
            }
        } else if self.source_raster != self.record_canvas {
            return Err(
                "native scene plate missing reviewed aperture for mismatched raster".into(),
            );
        }
        self.review_recipe
            .validate(self.record_canvas, self.working_gamut)?;
        let [si, so] = self.shot_native_envelope;
        let [pre, post] = self.handles;
        if !(si < so && so <= self.native_picture_count)
            || pre > MAX_HANDLES
            || post > MAX_HANDLES
            || pre > si
            || post > self.native_picture_count - so
        {
            return Err("native scene plate lacks requested physical source handles".into());
        }
        let first = si - pre;
        let last = so + post;
        if last - first > MAX_PLATES
            || self.physical_frames.len() != last - first
            || self.record_frame_map.len() != (end - start) as usize
        {
            return Err("native scene plate incomplete physical or record inventory".into());
        }
        for (i, f) in self.physical_frames.iter().enumerate() {
            if f.plate_index != i
                || f.plate_frame != 1001 - pre as i64 + i as i64
                || f.source_ordinal != first + i
                || !good_hash(&f.native_words_sha256)
                || f.source_pts < 0
                || f.source_interval_end_pts <= f.source_pts
                || f.source_interval_end_pts > self.source_out_exclusive_pts
                || (f.source_ordinal == 0 && f.source_pts != 0)
                || (f.source_ordinal + 1 == self.native_picture_count
                    && f.source_interval_end_pts != self.source_out_exclusive_pts)
                || (f.source_ordinal + 1 < self.native_picture_count
                    && f.source_interval_end_pts >= self.source_out_exclusive_pts)
                || (i > 0 && self.physical_frames[i - 1].source_interval_end_pts != f.source_pts)
            {
                return Err(
                    "native scene plate physical frame/hash/interval inventory is not contiguous"
                        .into(),
                );
            }
        }
        let mut lo = usize::MAX;
        let mut hi = 0;
        for (i, r) in self.record_frame_map.iter().enumerate() {
            let f = self
                .physical_frames
                .get(r.plate_index)
                .ok_or("native scene plate record map references missing frame")?;
            let (n, d) = rational(&r.source_tick_num, &r.source_tick_den)?;
            let a = i128::from(f.source_pts)
                .checked_mul(d)
                .ok_or("native plate source tick comparison overflow")?;
            let z = i128::from(f.source_interval_end_pts)
                .checked_mul(d)
                .ok_or("native plate source tick comparison overflow")?;
            if r.record_frame != start + i as i64
                || r.plate_frame != f.plate_frame
                || r.source_ordinal != f.source_ordinal
                || r.source_ordinal < si
                || r.source_ordinal >= so
                || n < a
                || n >= z
            {
                return Err("native scene plate record map disagrees with exact physical half-open interval".into());
            }
            lo = lo.min(r.source_ordinal);
            hi = hi.max(r.source_ordinal);
        }
        if [lo, hi + 1] != self.shot_native_envelope {
            return Err(
                "native scene plate source envelope does not equal actual record selection".into(),
            );
        }
        Ok(())
    }
}

pub(crate) fn plan_plate(p: &Project, id: &str, pre: usize, post: usize) -> Result<Ledger, String> {
    validate_project(p)?;
    if !decode_profile(p)?.is_managed() {
        return Err("native scene plate requires reviewed managed scene-linear original".into());
    }
    let (t, c) = p
        .tracks
        .iter()
        .find_map(|t| t.clips.iter().find(|c| c.id == id).map(|c| (t, &**c)))
        .ok_or("native scene plate requires a reviewed top-level picture clip")?;
    let Source::Media { asset } = &c.source else {
        return Err("native scene plate requires original media clip".into());
    };
    let b = p
        .editorial
        .original_vfr
        .get(asset)
        .ok_or("native scene plate requires reviewed original-native VFR binding")?;
    let clock = plan(p, c, b)?;
    if clock.len == 0 || clock.len > MAX_RECORD_FRAMES || pre > MAX_HANDLES || post > MAX_HANDLES {
        return Err("native scene plate exceeds bounded record/physical handles".into());
    }
    let mut record = Vec::new();
    record
        .try_reserve_exact(clock.len)
        .map_err(|_| "native plate record map allocation refused")?;
    let mut lo = usize::MAX;
    let mut hi = 0;
    for i in 0..clock.len {
        if i % 256 == 0 {
            crate::guard::check();
        }
        let ordinal = clock.ordinal(b, i)?;
        let (num, den) = if let Some(map) = &clock.timewarp {
            map.coordinate(i, b.exclusive_end_tick)?
        } else {
            (clock.base + (i as i128) * clock.step, clock.den)
        };
        let reduce = gcd(num, den);
        lo = lo.min(ordinal);
        hi = hi.max(ordinal);
        record.push(RecordSample {
            record_frame: clock.begin + i as i64,
            source_tick_num: (num / reduce).to_string(),
            source_tick_den: (den / reduce).to_string(),
            source_ordinal: ordinal,
            plate_index: 0,
            plate_frame: 0,
        });
    }
    let so = hi + 1;
    if lo < pre || post > b.presentation_ticks.len() - so {
        return Err("native scene plate lacks requested physical source handles".into());
    }
    let first = lo - pre;
    let last = so + post;
    if last - first > MAX_PLATES {
        return Err("native scene plate exceeds bounded physical frame count".into());
    }
    let mut physical = Vec::new();
    physical
        .try_reserve_exact(last - first)
        .map_err(|_| "native plate physical frame inventory allocation refused")?;
    for i in first..last {
        physical.push(PhysicalFrame {
            plate_index: i - first,
            plate_frame: 1001 + i as i64 - lo as i64,
            source_ordinal: i,
            source_pts: b.presentation_ticks[i],
            source_interval_end_pts: b
                .presentation_ticks
                .get(i + 1)
                .copied()
                .unwrap_or(b.exclusive_end_tick),
            native_words_sha256: b.hashes()[i].clone(),
        });
    }
    for r in &mut record {
        r.plate_index = r.source_ordinal - first;
        r.plate_frame = physical[r.plate_index].plate_frame;
    }
    let rate = crate::ext::reel_edl::exact_rate(p.fps)?;
    let l = Ledger {
        clip_id: id.into(),
        track_id: t.id.clone(),
        asset_id: asset.clone(),
        original_sha256: b.original_sha256.clone(),
        original_bytes: b.original_bytes,
        native_binding_sha256: b.digest()?,
        native_pixel_format: b.layout()?.name().into(),
        native_source_color: if b.color()?.hlg() {
            "bt2020_hlg_scene".into()
        } else {
            "bt709_sdr".into()
        },
        source_raster: [b.width, b.height],
        record_canvas: [p.width, p.height],
        source_time_base: [b.source_time_base_num, b.source_time_base_den],
        native_picture_count: b.presentation_ticks.len(),
        source_out_exclusive_pts: b.exclusive_end_tick,
        record_rate: [rate.num, rate.den],
        record_interval: [clock.begin, clock.begin + clock.len as i64],
        working_gamut: p.color_pipeline.working_gamut,
        reference_white: p.color_pipeline.reference_white,
        reformat: b.reformat,
        review_recipe: ReviewRecipe::from_clip(c),
        shot_native_envelope: [lo, so],
        handles: [pre, post],
        physical_frames: physical,
        record_frame_map: record,
    };
    l.validate()?;
    Ok(l)
}

fn binding_for<'a>(p: &'a Project, l: &Ledger) -> Result<&'a Binding, String> {
    let b = p
        .editorial
        .original_vfr
        .get(&l.asset_id)
        .ok_or("native scene plate source binding removed")?;
    if b.digest()? != l.native_binding_sha256 || b.original_sha256 != l.original_sha256 {
        return Err("native scene plate original source binding changed".into());
    }
    Ok(b)
}

/// Sequential full original source frames, not record frames. The callback
/// receives a complete admitted raw-geometry working-linear plate only.
pub(crate) fn stream(
    p: &Project,
    l: &Ledger,
    mut write: impl FnMut(&PhysicalFrame, Frame) -> Result<(), String>,
) -> Result<(), String> {
    let b = binding_for(p, l)?;
    let (path, fp, _) = prepare_identity(p, &l.asset_id, b, &mut BTreeMap::new())?;
    let layout = b.layout()?;
    crate::resource_limits::reserve(managed::scratch_bytes(
        b.width as usize,
        b.height as usize,
        layout,
    )?)?;
    let d = deadline()?;
    let snapshot = Snapshot::capture(&path, d)?;
    if !same_fp(snapshot.original_fingerprint(), &fp) {
        return Err("native scene plate source changed before immutable physical read".into());
    }
    let mut converter = managed::Converter::new_profile(
        b.width as usize,
        b.height as usize,
        l.working_gamut,
        layout,
        b.color()?,
    )?;
    let ord = l
        .physical_frames
        .iter()
        .map(|f| f.source_ordinal)
        .collect::<Vec<_>>();
    let filter = select_expr(&ord);
    let mut reader = decode_selected(
        snapshot.member(),
        &filter,
        ord.len(),
        layout.frame_bytes(b.width as usize, b.height as usize)?,
        layout.ffmpeg_exact(),
        d,
    )?;
    for row in &l.physical_frames {
        let raw = reader
            .next()?
            .ok_or("native scene plate short original ordinal read")?;
        if crate::deps::sha256_hex(&raw) != row.native_words_sha256 {
            return Err(format!(
                "native scene plate original word hash differs at ordinal {}",
                row.source_ordinal
            ));
        }
        let pixels = converter.decode(&raw)?;
        write(
            row,
            Frame {
                w: b.width as usize,
                h: b.height as usize,
                d: pixels,
            },
        )?;
    }
    if reader.next()?.is_some() {
        return Err("native scene plate unexpected surplus physical frames".into());
    }
    reader.finish()?;
    snapshot.verify_snapshot(d)?;
    snapshot.verify_original(&path, d)
}
pub(crate) fn verify_original(p: &Project, l: &Ledger) -> Result<(), String> {
    current(p, &l.asset_id, binding_for(p, l)?)?;
    Ok(())
}

/// Full opaque facility beauty admitted at original native raster. Derive
/// a separate record-grid still; never alter the retained native EXR bytes.
pub(crate) fn review_frame(l: &Ledger, source: Frame, apply_recipe: bool) -> Result<Frame, String> {
    let [w, h] = l.source_raster.map(|v| v as usize);
    if (source.w, source.h) != (w, h)
        || source.d.len() != w * h * 4
        || source
            .d
            .chunks_exact(4)
            .any(|p| p[3] != 1. || !p[..3].iter().all(|v| v.is_finite()))
    {
        return Err(
            "native scene return requires finite full opaque FLOAT32 facility beauty".into(),
        );
    }
    let [cw, ch] = l.record_canvas.map(|v| v as usize);
    let mut frame = if let Some(spec) = l.reformat {
        crate::resource_limits::reserve(spec.scratch_bytes(w as u32, h as u32)?)?;
        let data = aperture::Mapper::new(spec, w as u32, h as u32)?.apply(&source.d)?;
        Frame {
            w: cw,
            h: ch,
            d: data,
        }
    } else {
        source
    };
    if !apply_recipe {
        return Ok(frame);
    }
    if let Some(params) = l.review_recipe.grade_params(l.working_gamut)? {
        // Exactly the existing native linear_grade evaluator, not a second
        // implementation of the user's reviewed grading operation.
        crate::color::linear::apply(&params, &mut frame, 0.)?;
    }
    let (dx, dy) = (l.review_recipe.x as i64, l.review_recipe.y as i64);
    let a = l.review_recipe.opacity as f32;
    let mut out = Frame::new(cw, ch);
    for y in 0..ch {
        crate::guard::check();
        let sy = y as i64 - dy;
        if !(0..ch as i64).contains(&sy) {
            continue;
        }
        for x in 0..cw {
            let sx = x as i64 - dx;
            if !(0..cw as i64).contains(&sx) {
                continue;
            }
            let i = (sy as usize * cw + sx as usize) * 4;
            let alpha = frame.d[i + 3] * a;
            if alpha > 0. {
                let at = (y * cw + x) * 4;
                out.d[at..at + 3].copy_from_slice(&frame.d[i..i + 3]);
                out.d[at + 3] = alpha;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_scene_plate_reduced_rational_rejects_invalid_manifest_coordinates() {
        assert_eq!(
            rational("4994000011", "10000000").unwrap(),
            (4994000011, 10000000)
        );
        assert!(rational("02", "3").is_err());
        assert!(rational("2", "4").is_err());
        assert!(rational("3", "0").is_err());
    }
}
