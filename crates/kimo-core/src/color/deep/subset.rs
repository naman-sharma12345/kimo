//! Registered deep crop/pad and physical slab isolation. No sorting, merging,
//! flattening, interpolation, or multi-sample loss. Volumes clipped by the
//! depth slab preserve original homogeneous optical density and source radiance.
use super::{err, io, math, Res, Sample};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Role {
    #[default]
    Beauty,
    Holdout,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_path: PathBuf,
    source_part_index: Option<usize>,
    source_channels: Option<io::Route>,
    path: PathBuf,
    #[serde(default)]
    role: Role,
    data_window: Option<[i32; 4]>,
    depth_range: Option<[f32; 2]>,
    tile_size: Option<[usize; 2]>,
    #[serde(default)]
    compression: io::OutputCompression,
}

fn slab(s: Sample, [near, far]: [f32; 2]) -> Res<Option<(Sample, bool)>> {
    if s.back <= s.z {
        return Ok((near <= s.z && s.z < far).then_some((s, false)));
    }
    let z = near.max(s.z);
    let back = far.min(s.back);
    if z >= back {
        return Ok(None);
    }
    if z == s.z && back == s.back {
        return Ok(Some((s, false)));
    }
    // f64 difference matters for large physical depth values separated by
    // only a few representable f32 depths. No alpha cancellation for tiny A.
    let fraction = (f64::from(back) - f64::from(z)) / (f64::from(s.back) - f64::from(s.z));
    let a = f64::from(s.rgba[3]);
    let new_a = if a == 1. {
        1.
    } else {
        -((-a).ln_1p() * fraction).exp_m1()
    };
    let scale = if a == 0. { fraction } else { new_a / a };
    let [r, g, b, _] = s.rgba.map(f64::from);
    Ok(Some((
        Sample {
            z,
            back,
            rgba: math::checked([r * scale, g * scale, b * scale, new_a])?,
        },
        true,
    )))
}

fn validate_path(path: &Path) -> Res<()> {
    if path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("exr"))
    {
        Ok(())
    } else {
        err("deep subset requires .exr paths")
    }
}

/// Admit a source row and its output scratch under one aggregate operation
/// budget before allocating. An off-window row is still decoded/validated,
/// never skipped as a shortcut around malformed selected samples.
fn decode_row(
    reader: &mut io::Reader,
    writer: &io::Writer,
    row: usize,
    output_width: usize,
    available: u64,
) -> Res<io::Row> {
    let planned = reader.retained_chunks_bytes() as u64
        + writer.retained_bytes() as u64
        + reader.row_plan(row) as u64;
    if planned > available {
        return err("deep subset row/tile-strip memory exceeds budget");
    }
    let n = reader.prepare_row(row)?;
    let scratch = if output_width == 0 {
        0
    } else {
        (1 << 20) + output_width * 16 + n * 64
    };
    if planned + scratch as u64 > available {
        return err("deep subset input plus output row exceeds memory budget");
    }
    crate::resource_limits::reserve(scratch)?;
    let decoded = reader.row(row)?;
    // The scanline allocation is now live. Check the output scratch
    // against actual process headroom again before returning it.
    crate::resource_limits::reserve(scratch)?;
    Ok(decoded)
}

pub(crate) fn run(a: &Value) -> Result<Value, String> {
    inner(a).map_err(|e| format!("deep subset: {e}"))
}
fn inner(a: &Value) -> Res<Value> {
    let r: Request = serde_json::from_value(a.clone())?;
    validate_path(&r.source_path)?;
    validate_path(&r.path)?;
    if r.path.canonicalize().ok().as_ref() == Some(&r.source_path.canonicalize()?) {
        return err("cannot overwrite the deep source");
    }
    if let Some([near, far]) = r.depth_range {
        if !near.is_finite() || !far.is_finite() || near < 0. || far <= near {
            return err("depth_range requires finite nonnegative near < far at float32 precision");
        }
    }
    let matte = matches!(r.role, Role::Holdout);
    let limits = crate::resource_limits::current();
    let memory = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64);
    let fixed = 8u64 << 20;
    let available = memory
        .checked_sub(fixed)
        .ok_or("insufficient deep subset memory")?;
    if available == 0 {
        return err("insufficient deep subset memory");
    }
    crate::resource_limits::reserve(fixed as usize)?;
    let cap = (available / 256).min(524_288) as usize;
    let band = (available / 192).min(4_194_304) as usize;
    let total = limits.max_samples.min(256_000_000) as usize;
    let bytes = (available / 4).min(128 << 20) as usize;
    let mut reader = io::Reader::open(
        &r.source_path,
        r.source_part_index,
        matte,
        r.source_channels.as_ref(),
        limits.max_pixels,
        total,
        cap,
        band,
        bytes,
    )?;
    let layout = reader
        .lay
        .with_data_window(r.data_window.unwrap_or(reader.lay.data), limits.max_pixels)?;
    let mut in_window = 0usize;
    let mut emitted = 0usize;
    let mut clipped = 0usize;
    let dst = r.path.to_str().ok_or("invalid deep subset output path")?;
    crate::render::staged_output::publish_completed(dst, |stage| {
        let mut process = || -> Res<()> {
            let mut writer = if matte {
                io::Writer::create_matte(stage, &layout, r.tile_size, band, r.compression)?
            } else {
                io::Writer::create(stage, &layout, true, r.tile_size, band, r.compression)?
            };
            let input_y0 = i64::from(reader.lay.data[1]);
            let input_h = reader.lay.h;
            let mut next = 0usize;
            for j in 0..layout.h {
                crate::guard::check();
                let y = i64::from(layout.data[1]) + j as i64;
                // Stream original rows before the selected crop, even when
                // the requested windows are entirely disjoint. Never loop
                // through the possibly enormous coordinate gap between them.
                while next < input_h && input_y0 + (next as i64) < y {
                    crate::guard::check();
                    let _ = decode_row(&mut reader, &writer, next, 0, available)?;
                    next += 1;
                }
                let original = if next < input_h && input_y0 + next as i64 == y {
                    let row = decode_row(&mut reader, &writer, next, layout.w, available)?;
                    next += 1;
                    Some(row)
                } else {
                    let plan = reader.retained_chunks_bytes() as u64
                        + writer.retained_bytes() as u64
                        + (1 << 20)
                        + (layout.w * 16) as u64;
                    if plan > available {
                        return err("deep subset padding row exceeds memory budget");
                    }
                    crate::resource_limits::reserve((1 << 20) + layout.w * 16)?;
                    None
                };
                let mut out = io::Row {
                    ends: Vec::with_capacity(layout.w),
                    data: Vec::new(),
                };
                for x in 0..layout.w {
                    if x % 256 == 0 {
                        crate::guard::check();
                    }
                    let x = i64::from(layout.data[0]) + x as i64;
                    let samples = reader.pixel(original.as_ref(), x);
                    in_window += samples.len();
                    for &s in samples {
                        let selected = match r.depth_range {
                            None => Some((s, false)),
                            Some(range) => slab(s, range)?,
                        };
                        if let Some((s, trim)) = selected {
                            if out.data.len() >= cap || emitted >= total {
                                return err("deep subset output exceeds sample limit");
                            }
                            clipped += usize::from(trim);
                            out.data.push(s);
                            emitted += 1;
                        }
                    }
                    out.ends.push(out.data.len());
                }
                writer.deep_row(out)?;
            }
            // Validate every remaining original selected row and the source
            // stamp BEFORE publishing, even if the new image is empty.
            while next < input_h {
                crate::guard::check();
                let _ = decode_row(&mut reader, &writer, next, 0, available)?;
                next += 1;
            }
            if reader.samples as u64 != reader.declared_samples() {
                return err("deep subset did not consume every declared original sample");
            }
            reader.unchanged()?;
            writer.finish()
        };
        process().map_err(|e| e.to_string())
    })?;
    Ok(json!({
        "path":dst,"format":if r.tile_size.is_some(){"deeptile"}else{"deepscanline"},
        "tile_size":r.tile_size,"compression":r.compression.label(),"role":if matte{"holdout"}else{"beauty"},
        "source_part_index":reader.part_index,"source_part_name":reader.part_name,
        "source_storage":if reader.is_tiled(){"deeptile"}else{"deepscanline"},
        "source_channels":reader.selected_channels,"source_ignored_channels":reader.ignored_channels,
        "source_data_window":reader.lay.data,"data_window":layout.data,"display_window":layout.display,
        "depth_range":r.depth_range,"source_samples":reader.samples,"output_deep_samples":emitted,
        "spatially_removed_samples":reader.samples-in_window,"depth_removed_samples":in_window-emitted,
        "clipped_volume_samples":clipped,"sample_order_preserved":true,"alpha":"associated",
        "output_channels":if matte{vec!["A","Z","ZBack"]}else{vec!["R","G","B","A","Z","ZBack"]},
        "sample_type":"float32","color_transform_applied":false
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independently_recombine_adjacent_subslabs_to_original_volume() {
        // Two clipped pieces, unlike splitting flat opacity arithmetically,
        // have the equivalent transmittance and radiance of the original.
        // Include subnormal opacity, near-opaque density and alpha-zero light.
        for a in [0., f32::MIN_POSITIVE, 1e-20, 0.00001, 0.75, 0.99999994, 1.] {
            let s = Sample {
                z: 1.,
                back: 11.,
                rgba: [3., -7., 1.25, a],
            };
            let (left, changed) = slab(s, [1., 4.125]).unwrap().unwrap();
            assert!(changed);
            let (right, changed) = slab(s, [4.125, 11.]).unwrap().unwrap();
            assert!(changed);
            // Independent transmittance product and alpha blend over the
            // two geometrically adjacent, nonoverlapping subintervals.
            let t = 1. - f64::from(left.rgba[3]);
            for c in 0..4 {
                let got = f64::from(left.rgba[c]) + t * f64::from(right.rgba[c]);
                let want = f64::from(s.rgba[c]);
                assert!(
                    (got - want).abs() <= want.abs() * 3e-7 + 1e-45,
                    "{a} {c}: {got} vs {want}"
                );
            }
        }
    }
    #[test]
    fn one_representable_depth_step_at_large_world_distance() {
        let z = 1e20f32;
        let mid = f32::from_bits(z.to_bits() + 1);
        let back = f32::from_bits(z.to_bits() + 3);
        let s = Sample {
            z,
            back,
            rgba: [6., -3., 9., 0.875],
        };
        // One third of the volume, exactly 1/3 of optical depth:
        // original transmittance 1/8 becomes 1/2.
        let (out, changed) = slab(s, [z, mid]).unwrap().unwrap();
        assert!(changed);
        assert_eq!((out.z, out.back), (z, mid));
        assert_eq!(out.rgba[3], 0.5);
        for i in 0..3 {
            assert!((out.rgba[i] - s.rgba[i] * (4. / 7.)).abs() < 1e-6);
        }
    }
}
