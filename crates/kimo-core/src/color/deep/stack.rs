//! One optical sweep over N original plates, not a chain of pairwise renders.
//! Intermediates would round alpha and destroy multiplicity of opaque samples.
//! All selected inputs share one coordinate system and one aggregate budget.
use super::{err, io, math, Res, Sample, PER_PIXEL};
use io::flat_aov::{FlatAovChannel, FlatAovWriter};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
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
    #[serde(default)]
    compression: io::OutputCompression,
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
    if !deep && (args.get("tile_size").is_some() || args.get("compression").is_some()) {
        return err("tile_size and compression apply to deep stack merge only");
    }
    let inputs: Vec<_> = r
        .plates
        .iter()
        .map(|v| (v, false))
        .chain(r.holdouts.iter().map(|v| (v, true)))
        .collect();
    let OpenedStack {
        mut readers,
        layout,
        total_samples,
        total_bytes,
        retained,
        available,
        cap,
        band,
        sample_limit,
    } = open_stack(&inputs, &r.path)?;
    let mut work = 256_000_000usize;
    let mut emitted = 0usize;
    let dst = r.path.to_str().ok_or("invalid deep stack output path")?;
    crate::render::staged_output::publish_completed(dst, |stage| {
        let mut process = || -> Res<()> {
            let mut writer =
                io::Writer::create(stage, &layout, deep, r.tile_size, band, r.compression)?;
            let mut row_indices = vec![None; count];
            for y in 0..layout.h {
                crate::guard::check();
                let y = i64::from(layout.data[1]) + y as i64;
                let rows = stack_rows(
                    &mut readers,
                    &mut row_indices,
                    y,
                    layout.w,
                    retained,
                    writer.retained_bytes() as u64,
                    available,
                    0,
                )?;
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
            verify_readers(&readers)?;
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
        "tile_size":r.tile_size,"compression":r.compression.label(),"inputs":report,"beauty_count":beauties,"holdout_count":count-beauties,
        "input_samples":total_samples,"input_decoded_bytes":total_bytes,
        "output_deep_samples":if deep{Some(emitted)}else{None},
        "data_window":layout.data,"display_window":layout.display,"alpha":"associated",
        "color_transform_applied":false,"sample_type":"float32","intermediate_deep_writes":0}),
    )
}

struct OpenedStack {
    readers: Vec<io::Reader>,
    layout: io::Layout,
    total_samples: u64,
    total_bytes: u64,
    retained: u64,
    available: u64,
    cap: usize,
    band: usize,
    sample_limit: u64,
}
fn open_stack(inputs: &[(&Input, bool)], path: &Path) -> Res<OpenedStack> {
    let count = inputs.len();
    check_path(path)?;
    let dst_id = path.canonicalize().ok();
    for &(input, _) in inputs {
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
    for &(input, matte) in inputs {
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
    Ok(OpenedStack {
        readers,
        layout,
        total_samples,
        total_bytes,
        retained,
        available,
        cap,
        band,
        sample_limit,
    })
}
fn stack_rows(
    readers: &mut [io::Reader],
    row_indices: &mut [Option<usize>],
    y: i64,
    width: usize,
    retained: u64,
    writer_retained: u64,
    available: u64,
    extra_scratch: u64,
) -> Res<Vec<Option<io::Row>>> {
    let mut planned = retained
        .checked_add(writer_retained)
        .ok_or("deep stack memory overflow")?;
    for (slot, reader) in row_indices.iter_mut().zip(readers.iter()) {
        *slot = reader.input_row(y);
        if let Some(i) = *slot {
            planned = planned
                .checked_add(reader.row_plan(i) as u64)
                .ok_or("deep stack memory overflow")?;
        }
    }
    if planned > available {
        return err("aggregate deep stack row/tile-strip memory exceeds session budget");
    }
    let mut n = 0usize;
    for (r, i) in readers.iter_mut().zip(row_indices.iter()) {
        if let Some(i) = *i {
            n = n
                .checked_add(r.prepare_row(i)?)
                .ok_or("deep stack row overflow")?;
        }
    }
    if n > MAX_ROW_SAMPLES {
        return err("aggregate deep stack row sample limit exceeded");
    }
    let scratch = (1u64 << 20) + width as u64 * 64 + n as u64 * 196 + extra_scratch;
    if planned.checked_add(scratch).is_none_or(|v| v > available) {
        return err("aggregate deep stack composite row exceeds memory budget");
    }
    crate::resource_limits::reserve(usize::try_from(scratch)?)?;
    readers
        .iter_mut()
        .zip(row_indices.iter())
        .map(|(r, i)| i.map(|i| r.row(i)).transpose())
        .collect::<Res<_>>()
}
fn verify_readers(readers: &[io::Reader]) -> Res<()> {
    for reader in readers {
        if reader.samples as u64 != reader.declared_samples() {
            return err("deep stack did not consume every declared original sample");
        }
        reader.unchanged()?;
    }
    Ok(())
}

/// Explicit independent label for a source plate; no inference from asset
/// names, layer names or external object-ID conventions.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NamedInput {
    label: String,
    source_path: PathBuf,
    part_index: Option<usize>,
    channels: Option<io::Route>,
}
impl NamedInput {
    fn into_parts(self) -> (String, Input) {
        (
            self.label,
            Input {
                source_path: self.source_path,
                part_index: self.part_index,
                channels: self.channels,
            },
        )
    }
}
fn yes() -> bool {
    true
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContributionRequest {
    plates: Vec<NamedInput>,
    #[serde(default)]
    holdouts: Vec<NamedInput>,
    path: PathBuf,
    #[serde(default = "yes")]
    include_total: bool,
    transmittance_channel: Option<String>,
}
#[derive(Clone, Copy)]
enum Field {
    Layer(usize, usize),
    Total(usize),
    Transmittance,
}
fn channel_name(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}
fn contribution_channels(
    labels: &[String],
    beauties: usize,
    total: bool,
    trans: &str,
) -> Res<(Vec<FlatAovChannel>, Vec<Field>)> {
    let mut list = BTreeMap::new();
    let mut put = |name: String, field: Field, p_linear: bool| -> Res<()> {
        if list.insert(name, (field, p_linear)).is_some() {
            return err("duplicate flat deep contribution output name");
        }
        Ok(())
    };
    let rgba = ["R", "G", "B", "A"];
    for (i, label) in labels.iter().enumerate() {
        if !channel_name(label, 253) {
            return err("deep contribution labels require 1..253 ASCII letters, digits, dots, underscores or hyphens");
        }
        if i < beauties {
            for (slot, name) in rgba.iter().enumerate() {
                put(format!("{label}.{name}"), Field::Layer(i, slot), slot == 3)?;
            }
        } else {
            put(format!("{label}.A"), Field::Layer(i, 3), true)?;
        }
    }
    if total {
        for (slot, name) in rgba.iter().enumerate() {
            put((*name).into(), Field::Total(slot), slot == 3)?;
        }
    }
    if !channel_name(trans, 255) || matches!(trans, "R" | "G" | "B" | "A") {
        return err("invalid named deep ray transmittance channel");
    }
    put(trans.into(), Field::Transmittance, true)?;
    let mut channels = Vec::with_capacity(list.len());
    let mut fields = Vec::with_capacity(list.len());
    for (name, (field, p_linear)) in list {
        channels.push(FlatAovChannel { name, p_linear });
        fields.push(field);
    }
    Ok((channels, fields))
}
pub(crate) fn contributions(args: &Value) -> Result<Value, String> {
    contributions_inner(args).map_err(|e| format!("deep stack contributions: {e}"))
}
fn contributions_inner(args: &Value) -> Res<Value> {
    let r: ContributionRequest = serde_json::from_value(args.clone())?;
    let beauties = r.plates.len();
    let count = beauties
        .checked_add(r.holdouts.len())
        .ok_or("stack size overflow")?;
    if beauties == 0 || count > MAX_INPUTS {
        return err(
            "deep stack contributions requires 1..16 original layers with at least one beauty",
        );
    }
    let trans = r.transmittance_channel.as_deref().unwrap_or("ray.T");
    let (labels, owned): (Vec<_>, Vec<_>) = r
        .plates
        .into_iter()
        .chain(r.holdouts)
        .map(NamedInput::into_parts)
        .unzip();
    let (channels, fields) = contribution_channels(&labels, beauties, r.include_total, trans)?;
    let inputs: Vec<_> = owned
        .iter()
        .enumerate()
        .map(|(i, v)| (v, i >= beauties))
        .collect();
    let OpenedStack {
        mut readers,
        layout,
        total_samples,
        total_bytes,
        retained,
        available,
        ..
    } = open_stack(&inputs, &r.path)?;
    // Stricter W14 profile only: no implicit display-transfer or ambiguous
    // conflicting alias. Unknown but explicit matching lin_*_scene primary
    // declarations are legal because attribution does not transform gamut.
    for reader in &readers[..beauties] {
        super::transform::verify_contribution_linear(&reader.lay, reader.aces_container)?;
    }
    let named:Vec<_>=labels.iter().zip(&readers).enumerate().map(|(i,(label,v))|json!({"label":label,"role":if i<beauties{"beauty"}else{"holdout"},"part_index":v.part_index,"part_name":v.part_name,"selected_channels":v.selected_channels,"output_channels":if i<beauties{["R","G","B","A"].iter().map(|n|format!("{label}.{n}")).collect::<Vec<_>>()}else{vec![format!("{label}.A")]}})).collect();
    let manifest = json!({"model":"kimo-original-stack-contributions-v1","layers":named,"include_total_beauty_rgba":r.include_total,"transmittance_channel":trans});
    let mut attrs = layout.meta.clone();
    attrs.insert(
        b"kimoDeepStackContributions".to_vec(),
        (b"string".to_vec(), serde_json::to_vec(&manifest)?),
    );
    let dst = r
        .path
        .to_str()
        .ok_or("invalid deep contribution output path")?;
    let mut work = 256_000_000usize;
    crate::render::staged_output::publish_completed(dst, |stage| {
        let process = || -> Res<()> {
            let mut writer = FlatAovWriter::create(stage, &layout, &channels, attrs)?;
            let mut row_indices = vec![None; count];
            let mut values = Vec::<[f64; 4]>::with_capacity(count);
            let mut encoded = Vec::<[f32; 4]>::with_capacity(count);
            for y in 0..layout.h {
                crate::guard::check();
                let rows = stack_rows(
                    &mut readers,
                    &mut row_indices,
                    i64::from(layout.data[1]) + y as i64,
                    layout.w,
                    retained,
                    writer.retained(),
                    available,
                    layout.w as u64 * channels.len() as u64 * 8 + 4096,
                )?;
                let mut planes = vec![vec![0f32; layout.w]; channels.len()];
                // Pixel views borrow this row's decoded sample storage. Allocate once
                // per row, then reuse for its pixels; no borrow crosses a row checkout.
                let mut pixel = Vec::with_capacity(count);
                for x in 0..layout.w {
                    if x % 256 == 0 {
                        crate::guard::check();
                    }
                    pixel.clear();
                    let ax = i64::from(layout.data[0]) + x as i64;
                    for (j, (reader, row)) in readers.iter().zip(&rows).enumerate() {
                        pixel.push((reader.pixel(row.as_ref(), ax), j >= beauties));
                    }
                    let (t, total) =
                        math::stack_contributions(&pixel, &mut work, &mut values, r.include_total)?;
                    let t = t as f32;
                    let total = total.unwrap_or([0.; 4]);
                    encoded.clear();
                    for p in &values {
                        encoded.push(math::checked(*p)?);
                    }
                    for (plane, field) in planes.iter_mut().zip(&fields) {
                        plane[x] = match *field {
                            Field::Layer(i, c) => encoded[i][c],
                            Field::Total(c) => total[c],
                            Field::Transmittance => t,
                        };
                    }
                }
                writer.row(&planes)?;
            }
            verify_readers(&readers)?;
            writer.finish()
        };
        process().map_err(|e| e.to_string())
    })?;
    let layers:Vec<_>=labels.iter().zip(&readers).enumerate().map(|(i,(label,reader))|json!({"label":label,"source_path":owned[i].source_path,"role":if i<beauties{"beauty"}else{"holdout"},"part_index":reader.part_index,"samples":reader.samples,"selected_channels":reader.selected_channels})).collect();
    Ok(
        json!({"path":dst,"format":"scanlineimage","sample_type":"FLOAT","deep_output":false,"source_files_untouched":true,"layers":layers,"beauty_count":beauties,"holdout_count":count-beauties,"input_samples":total_samples,"input_decoded_bytes":total_bytes,"output_channels":channels.iter().map(|c|json!({"name":c.name,"p_linear":c.p_linear})).collect::<Vec<_>>(),"transmittance_channel":trans,"include_total_beauty_rgba":r.include_total,"data_window":layout.data,"display_window":layout.display,"color_transform_applied":false,"intermediate_deep_writes":0,"charged_work_units":256_000_000usize-work,"model":"joint_original_stack_associated_radiance_and_visible_absorption_contributions"}),
    )
}
