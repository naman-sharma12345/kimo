//! External DCC motion AOV, indexed by the *current beauty* pixel center.
//! The interval and raster convention are explicitly authored; validity is
//! supplied by the source renderer, not recomputed optical flow or geometry.
//! The host consumes one registered flat displacement, not a new time sample.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Units {
    Pixels,
    NormalizedCanvas,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum YAxis {
    Down,
    Up,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Direction {
    CurrentToTarget,
    TargetToCurrent,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MotionSpec {
    xy: [String; 2],
    validity: String,
    units: Units,
    y_axis: YAxis,
    direction: Direction,
    signed_interval_bits: u64,
}
impl MotionSpec {
    pub(super) fn check(&self, coverage: &str) -> Result<(), String> {
        let dt = f64::from_bits(self.signed_interval_bits);
        if !dt.is_finite() || !(1e-6..=10.).contains(&dt.abs()) {
            return Err(
                "external motion signed interval must be finite, nonzero and 1us..10s in magnitude"
                    .into(),
            );
        }
        let mut used = BTreeSet::new();
        for name in [
            self.xy[0].as_str(),
            self.xy[1].as_str(),
            &self.validity,
            coverage,
        ] {
            if name.is_empty() || name.len() > 255 || !used.insert(name) {
                return Err("external motion requires four distinct nonempty F32 XY/validity/coverage channel names".into());
            }
        }
        Ok(())
    }
    pub(super) fn required_offset(&self, fps: f64) -> Result<f64, String> {
        let off = f64::from_bits(self.signed_interval_bits) * fps;
        if !fps.is_finite() || fps <= 0. || !off.is_finite() || off == 0. || off.abs() > 8. + 1e-10
        {
            return Err("external motion interval must correspond to a nonzero offset within ±8 project frames".into());
        }
        Ok(off)
    }
    fn check_offset(&self, fps: f64, actual: f64) -> Result<(), String> {
        let required = self.required_offset(fps)?;
        // Numerical tolerance covers only roundtrip multiplication, never a
        // different frame or direction. Values are fixed to the attached map.
        if !actual.is_finite() || (actual - required).abs() > required.abs() * 1e-10 {
            return Err(format!("external motion frame_offset must equal pinned signed_interval_seconds × current project fps ({required}), not a dynamic timeline sample"));
        }
        Ok(())
    }
    pub(super) fn validate_consumer(
        &self,
        p: &Project,
        c: &Clip,
        e: &crate::model::Effect,
        historical: bool,
    ) -> Result<(), String> {
        if !matches!(
            e.kind.as_str(),
            "motion_vector_extract" | "motion_speed_matte"
        ) {
            return Err("external motion attachment supplies signed motion_vector_extract and motion_speed_matte only".into());
        }
        if !e.strings.is_empty() {
            return Err("external motion consumer cannot mix an auxiliary pass with effect masks, bindings or color-domain wrappers; apply ordinary image operations afterwards".into());
        }
        let q = e.params.get("frame_offset");
        if q.is_some_and(|v| !v.keys.is_empty() || !v.expr.is_empty()) {
            return Err(
                "external motion frame_offset is static and may not be keyframed or expressed"
                    .into(),
            );
        }
        if !historical
            && (p.links.iter().any(|l| {
                l.clip_id == c.id
                    && l.effect_id.as_deref() == Some(e.id.as_str())
                    && l.property == "frame_offset"
            }) || p.expr_scripts.iter().any(|l| {
                l.clip_id == c.id
                    && l.effect_id.as_deref() == Some(e.id.as_str())
                    && l.property == "frame_offset"
            }))
        {
            return Err("external motion frame_offset cannot be linked or driven".into());
        }
        self.check_offset(p.fps, q.map_or(1., |v| v.base))
    }
    pub(super) fn validate_runtime(
        &self,
        effect: &str,
        params: &kimo_ec::Params,
        fps: f64,
    ) -> Result<(), String> {
        match effect {
            "kimo.3d.motion_vector_extract"=>{
                if params.e("display")>1{return Err("motion vector display must be raw (0) or false color (1)".into());}
                let v=params.f("displayScale");
                if !v.is_finite()||!(1e-6..=1e7).contains(&v){return Err("invalid motion vector display scale".into());}
            }
            "kimo.3d.motion_speed_matte"=>{
                for name in ["speed","feather"]{
                    let v=params.f(name);
                    if !v.is_finite()||!(0.0..=1e7).contains(&v){return Err(format!("motion speed matte: invalid {name}"));}
                }
            }
            _=>return Err("external motion attachment supplies signed motion_vector_extract and motion_speed_matte only".into())
        }
        self.check_offset(fps, params.f("frameOffset"))
    }
    pub(super) fn planes(
        &self,
        k: &Key,
        beauty: &Frame,
        beauty_reg: &crate::color::exr_channels::Registration,
    ) -> Result<(kimo_ec::AuxChannels, usize), String> {
        let (pixels, reg) = crate::color::exr_channels::registered_motion(
            &k.aux,
            k.spec.part_index,
            [&self.xy[0], &self.xy[1]],
            &self.validity,
            &k.spec.coverage,
            k.dims,
        )?;
        if reg != *beauty_reg {
            return Err(
                "external motion display windows or declared camera/world-to-NDC matrices disagree"
                    .into(),
            );
        }
        let n = pixels.len();
        let bytes = n
            .checked_mul(16)
            .ok_or("external motion plane size overflow")?;
        crate::resource_limits::reserve(bytes)?;
        let (mut dx, mut dy, mut valid, mut cov) = (
            Vec::with_capacity(n),
            Vec::with_capacity(n),
            Vec::with_capacity(n),
            Vec::with_capacity(n),
        );
        let (w, h) = k.dims;
        let sign = if self.direction == Direction::TargetToCurrent {
            -1.0
        } else {
            1.0
        };
        let sy = if self.y_axis == YAxis::Up {
            -sign
        } else {
            sign
        };
        let unit = if self.units == Units::NormalizedCanvas {
            [w as f64, h as f64]
        } else {
            [1., 1.]
        };
        for (i, p) in pixels.into_iter().enumerate() {
            if i % 65536 == 0 {
                crate::guard::check();
            }
            let [raw_x, raw_y, v, c] = p;
            if v != 0. && v != 1. {
                return Err(format!(
                    "external motion validity must be binary 0 or 1 at sample {i}"
                ));
            }
            if c == 0. && v == 1. {
                return Err(format!(
                    "external motion validity without current beauty coverage at sample {i}"
                ));
            }
            if v == 0. {
                // Invalid samples can contain finite undefined vendor
                // vectors; their data is never interpreted or interpolated.
                dx.push(0.);
                dy.push(0.);
                valid.push(0.);
                cov.push(c);
                continue;
            }
            // Check the values we actually deliver (native F32 pixels),
            // including rounding at the display boundary.
            let x = (f64::from(raw_x) * unit[0] * sign) as f32;
            let y = (f64::from(raw_y) * unit[1] * sy) as f32;
            let target_x = (i % w) as f64 + 0.5 + f64::from(x);
            let target_y = (i / w) as f64 + 0.5 + f64::from(y);
            if !x.is_finite()
                || !y.is_finite()
                || !(0.0..w as f64).contains(&target_x)
                || !(0.0..h as f64).contains(&target_y)
            {
                return Err(format!("external motion declared-valid current pixel {i} maps outside target display window"));
            }
            dx.push(x);
            dy.push(y);
            valid.push(1.);
            cov.push(c);
        }
        validate_alpha(beauty, &cov)?;
        let mut out = kimo_ec::AuxChannels::new(w as u32, h as u32, (h as f32 / 1080.) as f64);
        out.channels.extend([
            ("Motion.X".into(), dx),
            ("Motion.Y".into(), dy),
            ("Motion.Valid".into(), valid),
            ("Coverage".into(), cov),
        ]);
        Ok((out, bytes))
    }
}

/// Relative acceptance for true DCC float rounding, with exact no-hit
/// agreement. An absolute 2e-5 floor would discard legitimate tiny opacity.
pub(super) fn validate_alpha(f: &Frame, coverage: &[f32]) -> Result<(), String> {
    if f.d.len()
        != coverage
            .len()
            .checked_mul(4)
            .ok_or("external motion coverage size overflow")?
    {
        return Err("external motion coverage raster mismatch".into());
    }
    for (i, (px, &c)) in f.d.chunks_exact(4).zip(coverage).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        let a = px[3];
        if !(0.0..=1.0).contains(&a)
            || !(0.0..=1.0).contains(&c)
            || ((a == 0.) != (c == 0.))
            || (f64::from(a) - f64::from(c)).abs() > 2e-5 * f64::from(a.max(c))
        {
            return Err(format!("external motion coverage differs from actual registered beauty alpha at sample {i}: {c} vs {a}"));
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    clip_id: String,
    path: String,
    part_index: Option<usize>,
    xy_channels: [String; 2],
    validity_channel: String,
    coverage_channel: String,
    units: Units,
    y_axis: YAxis,
    direction: Direction,
    signed_interval_seconds: f64,
    beauty_alpha: Alpha,
}
fn attach(ss: &mut Session, a: &Value) -> Result<Value, String> {
    // Explicitly reject invalid enum choices before reading any source.
    for (name, allowed) in [
        ("units", &["pixels", "normalized_canvas"][..]),
        ("y_axis", &["down", "up"][..]),
        ("direction", &["current_to_target", "target_to_current"][..]),
        ("beauty_alpha", &["straight", "associated"][..]),
    ] {
        if a.get(name)
            .is_some_and(|v| v.as_str().is_none_or(|v| !allowed.contains(&v)))
        {
            return Err(format!(
                "attach_flat_exr_motion invalid {name}: expected {}",
                allowed.join(" or ")
            ));
        }
    }
    let r: Request =
        serde_json::from_value(a.clone()).map_err(|e| format!("attach_flat_exr_motion: {e}"))?;
    let c = ss.project.find_clip(&r.clip_id).ok_or("no picture clip")?;
    if !c.effects.is_empty() {
        return Err("attach_flat_exr_motion must precede all source effects".into());
    }
    if r.part_index.unwrap_or(0) > 255 {
        return Err("external motion part_index must be 0..255".into());
    }
    let motion = MotionSpec {
        xy: r.xy_channels,
        validity: r.validity_channel,
        units: r.units,
        y_axis: r.y_axis,
        direction: r.direction,
        signed_interval_bits: r.signed_interval_seconds.to_bits(),
    };
    motion.check(&r.coverage_channel)?;
    let required_frame_offset = motion.required_offset(ss.project.fps)?;
    let (beauty, bs) = canonical_file(&source_path(&ss.project, c)?)?;
    let (aux, as_) = canonical_file(Path::new(&ss.project.resolve(&r.path)))?;
    let spec = Spec {
        part_index: r.part_index.unwrap_or(0),
        depth: String::new(),
        coverage: r.coverage_channel,
        normals: None,
        normal_axes: None,
        beauty_alpha: r.beauty_alpha,
        depth_convention: String::new(),
        depth_units: String::new(),
        beauty_sha256: hash(&beauty, &bs)?,
        aux_sha256: hash(&aux, &as_)?,
        beauty_gamut: input_gamut(&ss.project, c)?,
        beauty_white_bits: ss.project.color_pipeline.reference_white.to_bits(),
        crypto_layer: None,
        motion: Some(motion),
        crypto_shot: None,
    };
    spec.check()?;
    let profile = serde_json::to_string(&spec).map_err(|e| e.to_string())?;
    let mut reply = crate::commands::dispatch_nested(
        ss,
        "add_effect",
        &json!({"clip_id":r.clip_id,"kind":KIND,"params":{},"strings":{"aux_path":r.path,"profile":profile}}),
    )?;
    reply["required_frame_offset"] = json!(required_frame_offset);
    reply["validity_provenance"] = json!("external_declared_current_sample_correspondence");
    reply["motion_units"] = json!("signed_native_pixels_current_to_target_right_down");
    Ok(reply)
}
pub(super) fn command() -> Command {
    Command{name:"attach_flat_exr_motion",description:"Register an external signed-motion EXR AOV with explicit current-sample validity and interval. Full FLOAT lossless still RGBA beauty and XY/binary validity/coverage, identical display registration and optional camera matrices; declared current beauty-indexed vectors, pixels or normalized_canvas (width/height), Y up/down, current_to_target or target_to_current raw direction. Signed interval seconds defines target earlier/later; returns required_frame_offset = interval × project fps (nonzero within ±8). Validity supplied externally (not recomputed occlusion); valid target must lie on canvas and have current coverage, which equals beauty alpha. Invalid data canonicalized to zero. Use motion_vector_extract raw XY/validity or motion_speed_matte with required static frame_offset. Raw vectors remain pre-transform source pixels: subsequent placement or grading is ordinary image processing, not recomputed screen-space flow. Not temporal interpolation, optical flow or motion blur. Schema12.",
    schema:obj(vec![("clip_id",s("full-float registered current RGBA EXR clip")),("path",s("external exact motion EXR")),("part_index",n("exact flat part, default0")),
        ("xy_channels",json!({"type":"array","items":{"type":"string"},"minItems":2,"maxItems":2})),("validity_channel",s("explicit binary F32 validity")),("coverage_channel",s("explicit absolute F32 current coverage")),
        ("units",json!({"type":"string","enum":["pixels","normalized_canvas"]})),("y_axis",json!({"type":"string","enum":["down","up"]})),
        ("direction",json!({"type":"string","enum":["current_to_target","target_to_current"]})),("signed_interval_seconds",n("signed target instant minus current instant, seconds")),("beauty_alpha",json!({"type":"string","enum":["straight","associated"]}))],
        &["clip_id","path","xy_channels","validity_channel","coverage_channel","units","y_axis","direction","signed_interval_seconds","beauty_alpha"]),mutates:true,run:attach}
}
