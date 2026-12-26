//! One optical sweep over N original plates, not a chain of pairwise renders.
//! Intermediates would round alpha and destroy multiplicity of opaque samples.
//! All selected inputs share one coordinate system and one aggregate budget.
use super::{err, io, math, Res, Sample, PER_PIXEL};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

const MAX_INPUTS: usize = 16;
const MAX_CHUNKS: usize = 262_144;
const MAX_ROW_SAMPLES: usize = 1_048_576;
const MAX_PIXEL_VISITS: u64 = 256_000_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    source_path: PathBuf,
    part_index: Option<usize>,
    channels: Option<io::Route>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    plates: Vec<Input>,
    #[serde(default)]
    holdouts: Vec<Input>,
    path: PathBuf,
    tile_size: Option<[usize; 2]>,
}
fn check_path(p: &Path) -> Res<()> {
    if p.extension().is_some_and(|v| v.eq_ignore_ascii_case("exr")) {
        Ok(())
    } else {
        err("deep stack requires .exr paths")
    }
}
pub(crate) fn run(deep: bool, args: &Value) -> Result<Value, String> {
    inner(deep, args).map_err(|e| format!("deep stack: {e}"))
}
fn inner(deep: bool, args: &Value) -> Res<Value> {
    let r: Request = serde_json::from_value(args.clone())?;
    let beauties = r.plates.len();
    let count = beauties
        .checked_add(r.holdouts.len())
        .ok_or("stack size overflow")?;
    if beauties < (if deep { 2 } else { 1 }) || count > MAX_INPUTS {
        return err(
            "deep stack requires 2..16 beauty inputs for merge, 1..16 total inputs for flatten",
        );
    }
    if deep && args.get("holdouts").is_some() {
        return err("deep stack merge cannot retain holdouts as editable deep samples; flatten the stack instead");
    }
    if !deep && args.get("tile_size").is_some() {
        return err("tile_size applies to deep stack merge only");
    }
    check_path(&r.path)?;
    let dst_id = r.path.canonicalize().ok();
    let inputs: Vec<_> = r
        .plates
        .iter()
        .map(|v| (v, false))
        .chain(r.holdouts.iter().map(|v| (v, true)))
        .collect();
    for &(input, _) in &inputs {
        check_path(&input.source_path)?;
        if Some(input.source_path.canonicalize()?) == dst_id {
            return err("cannot overwrite a deep stack input");
        }
    }

    let limits = crate::resource_limits::current();
    let memory = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64);
    // Fixed headroom grows with file count for header/parser state. Chunks,
    // rows, strips and output-band storage are counted separately.
    let fixed = (8u64 << 20) + (count as u64) * (1 << 20);
    let available = memory
        .checked_sub(fixed)
        .ok_or("insufficient memory for multi-input deep stack")?;
    if available == 0 {
        return err("insufficient memory for multi-input deep stack");
    }
    crate::resource_limits::reserve(fixed as usize)?;
    let cap = (available / 256).min(524_288) as usize;
    let band = (available / 192).min(4_194_304) as usize;
    let bytes = (available / 4).min(128 << 20) as usize;
    let sample_limit = limits.max_samples.min(256_000_000);
    let mut readers = Vec::with_capacity(count);
    let mut total_samples = 0u64;
    let mut total_bytes = 0u64;
    let mut total_chunks = 0usize;
    let mut retained = 0u64;
    // Comparing only with an untagged first input could let a later pair with
    // contradictory known frame labels slip through. Compare every defined
    // effective label, including labels inherited within multipart files.
    let mut frame_label: Option<Vec<u8>> = None;
    let mut layout: Option<io::Layout> = None;
    for &(input, matte) in &inputs {
        crate::guard::check();
        let reader = io::Reader::open(
            &input.source_path,
            input.part_index,
            matte,
            input.channels.as_ref(),
            limits.max_pixels,
            sample_limit as usize,
            cap,
            band,
            bytes,
        )?;
        total_samples = total_samples
            .checked_add(reader.declared_samples())
            .ok_or("stack sample overflow")?;
        total_bytes = total_bytes
            .checked_add(reader.declared_bytes())
            .ok_or("stack byte overflow")?;
        total_chunks = total_chunks
            .checked_add(reader.chunk_count())
            .ok_or("stack chunk overflow")?;
        retained = retained
            .checked_add(reader.retained_chunks_bytes() as u64)
            .ok_or("stack memory overflow")?;
        if total_samples > sample_limit
            || total_bytes > (16u64 << 30)
            || total_chunks > MAX_CHUNKS
            || retained > available
        {
            return err(
                "aggregate deep stack samples, decoded bytes, chunk table or memory limit exceeded",
            );
        }
        if let Some(label) = reader.lay.time_code() {
            if frame_label.as_ref().is_some_and(|old| old != label) {
                return err("deep stack inputs have conflicting timeCode labels");
            }
            if frame_label.is_none() {
                frame_label = Some(label.to_vec());
            }
        }
        layout = Some(if let Some(out) = layout {
            if !out.compatible(&reader.lay, matte) {
                return err("deep stack registration, camera or color metadata differs");
            }
            out.union(&reader.lay, limits.max_pixels)?
        } else {
            reader.lay.clone()
        });
        readers.push(reader);
    }
    let layout = layout.ok_or("empty deep stack")?;
    if layout.w as u64 * layout.h as u64 * count as u64 > MAX_PIXEL_VISITS {
        return err("deep stack raster visit limit exceeded");
    }
    let mut work = 256_000_000usize;
    let mut emitted = 0usize;
    let dst = r.path.to_str().ok_or("invalid deep stack output path")?;
    crate::render::staged_output::publish_completed(dst, |stage| {
        let mut process = || -> Res<()> {
            let mut writer = io::Writer::create(stage, &layout, deep, r.tile_size, band)?;
            let mut row_indices = vec![None; count];
            for y in 0..layout.h {
                crate::guard::check();
                let y = i64::from(layout.data[1]) + y as i64;
                let mut planned = retained;
                planned = planned
                    .checked_add(writer.retained_bytes() as u64)
                    .ok_or("deep stack memory overflow")?;
                for (slot, reader) in row_indices.iter_mut().zip(&readers) {
                    *slot = reader.input_row(y);
                    if let Some(i) = *slot {
                        planned = planned
                            .checked_add(reader.row_plan(i) as u64)
                            .ok_or("deep stack memory overflow")?;
                    }
                }
                if planned > available {
                    return err(
                        "aggregate deep stack row/tile-strip memory exceeds session budget",
                    );
                }
                let mut n = 0usize;
                for (r, i) in readers.iter_mut().zip(&row_indices) {
                    if let Some(i) = *i {
                        n = n
                            .checked_add(r.prepare_row(i)?)
                            .ok_or("deep stack row overflow")?;
                    }
                }
                if n > MAX_ROW_SAMPLES {
                    return err("aggregate deep stack row sample limit exceeded");
                }
                let scratch = (1 << 20) + layout.w * 64 + n * 196;
                if planned
                    .checked_add(scratch as u64)
                    .is_none_or(|v| v > available)
                {
                    return err("aggregate deep stack composite row exceeds memory budget");
                }
                crate::resource_limits::reserve(scratch)?;
                let rows: Vec<Option<io::Row>> = readers
                    .iter_mut()
                    .zip(&row_indices)
                    .map(|(r, i)| i.map(|i| r.row(i)).transpose())
                    .collect::<Res<_>>()?;
                let mut pixel = Vec::with_capacity(count);
                let mut out = io::Row {
                    ends: Vec::new(),
                    data: Vec::new(),
                };
                let mut flat = Vec::new();
                if deep {
                    out.ends.reserve(layout.w);
                } else {
                    flat.reserve(layout.w);
                }
                for x in 0..layout.w {
                    if x % 256 == 0 {
                        crate::guard::check();
                    }
                    let x = i64::from(layout.data[0]) + x as i64;
                    pixel.clear();
                    // Every plate keeps its own absolute data window. Empty or
                    // out-of-window pixels have no samples; no interpolation.
                    for (j, (reader, row)) in readers.iter().zip(&rows).enumerate() {
                        pixel.push((reader.pixel(row.as_ref(), x), inputs[j].1));
                    }
                    let mut f = math::Flat::default();
                    let mut bins = 0usize;
                    math::sweep_stack(&pixel, &mut work, |z, back, bin| {
                        if deep {
                            bins += 1;
                            if bins > PER_PIXEL
                                || out.data.len() >= cap
                                || emitted as u64 >= sample_limit
                            {
                                return err("deep stack output exceeds sample limit");
                            }
                            let mut rgba = bin.rgba;
                            rgba[3] = bin.alpha;
                            out.data.push(Sample {
                                rgba: math::checked(rgba)?,
                                z,
                                back,
                            });
                            emitted += 1;
                        } else {
                            f.add(&bin);
                        }
                        Ok(())
                    })?;
                    if deep {
                        out.ends.push(out.data.len());
                    } else {
                        flat.push(f.finish()?);
                    }
                }
                if deep {
                    writer.deep_row(out)?;
                } else {
                    writer.flat_row(&flat)?;
                }
            }
            for reader in &readers {
                if reader.samples as u64 != reader.declared_samples() {
                    return err("deep stack did not consume every declared original sample");
                }
                reader.unchanged()?;
            }
            writer.finish()
        };
        process().map_err(|e| e.to_string())
    })?;
    let report:Vec<_>=readers.iter().zip(inputs).map(|(r,(input,matte))|json!({
        "source_path":input.source_path,"role":if matte{"holdout"}else{"beauty"},
        "part_index":r.part_index,"part_name":r.part_name,
        "storage":if r.is_tiled(){"deeptile"}else{"deepscanline"},
        "samples":r.samples,"channels":r.selected_channels,"ignored_channels":r.ignored_channels
    })).collect();
    Ok(
        json!({"path":dst,"format":if r.tile_size.is_some(){"deeptile"}else if deep{"deepscanline"}else{"scanlineimage"},
        "tile_size":r.tile_size,"inputs":report,"beauty_count":beauties,"holdout_count":count-beauties,
        "input_samples":total_samples,"input_decoded_bytes":total_bytes,
        "output_deep_samples":if deep{Some(emitted)}else{None},
        "data_window":layout.data,"display_window":layout.display,"alpha":"associated",
        "color_transform_applied":false,"sample_type":"float32","intermediate_deep_writes":0}),
    )
}
