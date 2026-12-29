//! Color basis and extinction are NOT editable opacity. Grade the original
//! selected associated radiance, then resolve this complete optical scene
//! against a reviewed ordinary opaque picture, once, in its original basis.
use super::super::chromatic::Optical;
use super::super::chromatic_finish::opaque_header;
use super::super::chromatic_over::read_single_flat_header;
use super::*;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Background {
    pub(super) path: PathBuf,
    pub(super) bytes: u64,
    pub(super) sha256: String,
}
pub(super) struct Grade {
    pub(super) gain: [f32; 3],
    pub(super) backings: Vec<Option<Background>>,
}
pub(super) fn request(v: &Value) -> Res<(Request, Grade)> {
    // Parse grade-only fields here; don't extend the W28 scalar contribution
    // command's accepted schema with a mode flag or silently ignored options.
    let mut j = v.clone();
    let raw: [f64; 3] = serde_json::from_value(
        j.as_object_mut()
            .and_then(|o| o.remove("gain_rgb"))
            .ok_or("missing gain_rgb")?,
    )?;
    if raw.iter().any(|v| !(0. ..=64.).contains(v)) {
        return err("chromatic selected RGB gains must be finite in [0,64]");
    }
    let gain = raw.map(|x| x as f32);
    let frames = j
        .get_mut("frames")
        .and_then(Value::as_array_mut)
        .filter(|f| (1..=MAX_FRAMES).contains(&f.len()))
        .ok_or("expected bounded reviewed frame list")?;
    let mut backings = Vec::with_capacity(frames.len());
    let mut total = 0u64;
    for f in frames {
        let b: Option<Background> = f
            .as_object_mut()
            .ok_or("invalid reviewed frame")?
            .remove("opaque_background")
            .map(serde_json::from_value)
            .transpose()?;
        if let Some(b) = &b {
            if b.bytes < 8
                || !b.path.is_absolute()
                || b.path.to_str().is_none_or(|s| s.len() > 4096)
                || !path_ok(&b.path)
                || !hash_ok(&b.sha256)
            {
                return err("invalid reviewed opaque background path, bytes, or SHA256");
            }
            total = total
                .checked_add(b.bytes)
                .filter(|x| *x <= MAX_BYTES)
                .ok_or("aggregate reviewed input bytes exceed 4 GiB")?;
        }
        backings.push(b);
    }
    let req: Request = serde_json::from_value(j)?;
    let area = u64::from(req.width) * u64::from(req.height);
    let visits = area
        .checked_mul((backings.len() + backings.iter().flatten().count()) as u64)
        .ok_or("graded frame raster visit budget overflow")?;
    if visits > MAX_PIXELS.min(crate::resource_limits::current().max_samples) {
        return err("graded shot raster visits exceed session bound");
    }
    for f in &req.frames {
        total = total
            .checked_add(f.bytes)
            .filter(|x| *x <= MAX_BYTES)
            .ok_or("aggregate reviewed deep and background bytes exceed 4 GiB")?;
    }
    Ok((req, Grade { gain, backings }))
}
pub(super) fn background(
    b: &Background,
    l: &Layout,
    spec: SequencePackageSpec,
    frame: i64,
    scratch: &Path,
    available: u64,
    encoded_remaining: &mut u64,
    pins: &mut Vec<Pin>,
) -> Res<crate::effects::Frame> {
    background_checked(
        b,
        l,
        spec,
        frame,
        scratch,
        available,
        encoded_remaining,
        pins,
        false,
    )
}
pub(super) fn background_checked(
    b: &Background,
    l: &Layout,
    spec: SequencePackageSpec,
    frame: i64,
    scratch: &Path,
    available: u64,
    encoded_remaining: &mut u64,
    pins: &mut Vec<Pin>,
    strict_source_clock: bool,
) -> Res<crate::effects::Frame> {
    let canonical = canonical_regular(&b.path)?;
    let plate = Plate {
        source_path: canonical.clone(),
        sha256: b.sha256.clone(),
    };
    let mut frame_budget = b.bytes.min(*encoded_remaining);
    let snapshot = Snapshot::copy(&plate, scratch.to_owned(), &mut frame_budget)?;
    if snapshot.stamp.len() != b.bytes || frame_budget != 0 {
        return err("reviewed background byte count mismatch");
    }
    *encoded_remaining = encoded_remaining
        .checked_sub(b.bytes)
        .ok_or("graded shot encoded input byte limit")?;
    let attrs = read_single_flat_header(&mut BufReader::new(File::open(&snapshot.path)?), true)?;
    let alpha = opaque_header(&attrs, l, spec)?;
    if strict_source_clock {
        for (key, v) in [
            (b"kimoPlateFrame".as_slice(), frame),
            (b"kimoPlateRateNum", spec.rate_num),
            (b"kimoPlateRateDen", spec.rate_den),
        ] {
            if i64::from(i32::from_le_bytes(
                fixed(&attrs, key, b"int", 4)?.try_into()?,
            )) != v
            {
                return err("reviewed shutter backing original source clock/phase differs");
            }
        }
        let fps = fixed(&attrs, b"framesPerSecond", b"rational", 8)?;
        let n = i64::from(i32::from_le_bytes(fps[..4].try_into()?));
        let d = i64::from(u32::from_le_bytes(fps[4..].try_into()?));
        if n <= 0
            || d == 0
            || i128::from(n) * i128::from(spec.rate_den)
                != i128::from(d) * i128::from(spec.rate_num)
        {
            return err("reviewed shutter backing standard source frame rate differs");
        }
    }
    let cfg = crate::color::exr_channels::SequenceFrameSpec {
        dims: (l.w, l.h),
        gamut: spec.gamut,
        white: spec.reference_white_nits,
        sample: exr::meta::attribute::SampleType::F32,
        alpha,
        source_frame: frame,
        rate: (spec.rate_num, spec.rate_den),
    };
    let mut limit = crate::resource_limits::current();
    limit.memory_bytes = available;
    let restore = crate::resource_limits::install(limit);
    let pic = crate::color::exr_channels::verified_sequence_frame(
        &snapshot.path,
        &cfg,
        usize::try_from(available)?,
    )?;
    drop(restore);
    snapshot.verify(&plate)?;
    if canonical_regular(&b.path)? != canonical {
        return err("reviewed background path changed after decode");
    }
    std::fs::remove_file(scratch)?;
    pins.push(Pin {
        requested: b.path.clone(),
        canonical,
        bytes: b.bytes,
        sha256: b.sha256.clone(),
        stamp: snapshot.stamp,
    });
    Ok(pic)
}
#[derive(Default, Serialize)]
pub(super) struct GradeCounts {
    /// A selected original can be visible in green but not red.
    selected_records_with_nonzero_weight_rgb: [u64; 3],
    rays_with_actual_opaque_sample_rgb_general: [u64; 4],
}
pub(super) fn row_pixels(
    reader: &RawReader,
    row: &RawRow,
    route: &Routes,
    map: &Mapping,
    gain: [f32; 3],
    bg: Option<&[f32]>,
    work: &mut usize,
    counts: &mut Counts,
    stats: &mut GradeCounts,
    extinction: &mut Sha256,
    word_hash: &mut Sha256,
) -> Res<Vec<Vec<f32>>> {
    route.ids.validate_row(row)?;
    let w = reader.source.lay.w;
    if bg.is_some_and(|b| b.len() != w * 4) {
        return err("unexpected background row extent");
    }
    let mut planes = vec![vec![0.; w]; 4]; // native file planes A,B,G,R
    let mut from = 0;
    let mut optical = Vec::new();
    let mut ids = Vec::new();
    let mut samples = Vec::new();
    let mut weights = Vec::new();
    let a = route
        .component_a
        .ok_or("missing original per-component alpha routes")?;
    let alphas = [a[0], a[1], a[2], route.rgba[3]];
    let back = route.back.ok_or("missing original ZBack")?;
    for (x, &to) in row.ends.iter().enumerate() {
        if x % 256 == 0 {
            crate::guard::check();
        }
        let n = to
            .checked_sub(from)
            .filter(|n| *n <= PER_PIXEL)
            .ok_or("chromatic object pixel exceeds optical sample limit")?;
        let log = (usize::BITS - (2 * n).leading_zeros()) as usize;
        charge(work, 1 + n * (16 + 4 * log))?;
        optical.clear();
        ids.clear();
        for j in from..to {
            let id = route.ids.read(row, j)?;
            if map.known.binary_search(&id).is_err() {
                return err("undeclared original chromatic sample ID");
            }
            let pick = map.selected.contains(&id);
            ids.push(pick);
            counts.selected_samples += u64::from(pick);
            let get = |slot| Optical::value(&reader.output_channels, row, slot, j);
            let z = get(route.z)?;
            let b = get(back)?;
            if z < 0. || b < z {
                return err("chromatic object grade requires finite nonnegative Z and ZBack >= Z");
            }
            let aa = [
                get(alphas[0])?,
                get(alphas[1])?,
                get(alphas[2])?,
                get(alphas[3])?,
            ];
            if aa.iter().any(|v| !(0. ..=1.).contains(v)) {
                return err("original chromatic opacity outside [0,1]");
            }
            let rgb = [
                get(route.rgba[0])?,
                get(route.rgba[1])?,
                get(route.rgba[2])?,
            ];
            optical.push((z, b, aa, rgb));
        }
        counts.source_samples += n as u64;
        let backdrop = bg.map(|b| &b[x * 4..x * 4 + 4]);
        if backdrop.is_some_and(|b| b[3] != 1. || b[..3].iter().any(|v| !v.is_finite())) {
            return err("chromatic finish backing must have finite RGB and exact unit opacity at every pixel");
        }
        let mut out = [0., 0., 0., 1.];
        for k in 0..4 {
            samples.clear();
            let mut exact_opaque = false;
            for &(z, back, aa, _) in &optical {
                exact_opaque |= aa[k] == 1.;
                samples.push(Sample {
                    z,
                    back,
                    rgba: [0., 0., 0., aa[k]],
                });
            }
            let t = math::visibility_weights_and_transmission(&samples, &[], work, &mut weights)?;
            if !t.is_finite() || !(0. ..=1.).contains(&t) {
                return err("invalid chromatic optical transmission");
            }
            extinction.update(&t.to_le_bytes());
            stats.rays_with_actual_opaque_sample_rgb_general[k] += u64::from(exact_opaque);
            // A tiny nonzero ray can underflow through many intervals, or
            // round to 1 if converted to an opacity. Neither proves opacity.
            if backdrop.is_none() && !exact_opaque {
                return err("explicit reviewed opaque background required: ray not actually opaque in all four channels");
            }
            if k == 3 {
                continue;
            }
            let mut sum = Sum::default();
            for (i, &w) in weights.iter().enumerate() {
                let g = if ids[i] {
                    if w > 0. {
                        stats.selected_records_with_nonzero_weight_rgb[k] += 1;
                    }
                    gain[k]
                } else {
                    1.
                };
                let v = f64::from(optical[i].3[k]) * f64::from(g);
                sum.weighted(w, v, work)?;
            }
            if let Some(b) = backdrop {
                sum.product(t, b[k], work)?;
            }
            out[k] = sum.f32(work)?;
        }
        for v in out {
            word_hash.update(&v.to_le_bytes());
        }
        for (p, v) in planes.iter_mut().zip([out[3], out[2], out[1], out[0]]) {
            p[x] = v;
        }
        from = to;
    }
    Ok(planes)
}
