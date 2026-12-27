//! Registered, scene-linear deep EXR preprocessing. No fallback to a flat Z pass.
#[path = "deep/io.rs"]
mod io;
#[path = "deep/math.rs"]
mod math;
#[path = "deep/stack.rs"]
pub(crate) mod stack;
#[path = "deep/subset.rs"]
pub(crate) mod subset;
#[path = "deep/transform.rs"]
pub(crate) mod transform;
pub(crate) fn resolve_ids(a: &serde_json::Value) -> Result<serde_json::Value, String> {
    io::raw::resolve_ids(a)
}
pub(crate) fn render_id_mattes(a: &serde_json::Value) -> Result<serde_json::Value, String> {
    io::raw::render_id_mattes(a)
}
pub(crate) fn annotate_visibility(a: &serde_json::Value) -> Result<serde_json::Value, String> {
    io::raw::annotate_visibility(a)
}
pub(crate) fn mask_ids(a: &serde_json::Value) -> Result<serde_json::Value, String> {
    io::raw::mask_ids(a)
}
pub(crate) fn remap_density(a: &serde_json::Value) -> Result<serde_json::Value, String> {
    io::raw::remap_density(a)
}
pub(crate) fn assemble_parts(a: &serde_json::Value) -> Result<serde_json::Value, String> {
    io::raw::assemble_parts(a)
}
pub(crate) fn join_raw(a: &serde_json::Value) -> Result<serde_json::Value, String> {
    io::raw::join_channels(a)
}
pub(crate) fn extract_raw(a: &serde_json::Value) -> Result<serde_json::Value, String> {
    io::raw::run(a)
}
use serde_json::{json, Value};
use std::path::Path;
type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
fn err<T>(message: &str) -> Res<T> {
    Err(message.to_owned().into())
}
const PER_PIXEL: usize = 4096;
#[derive(Clone, Copy, Default)]
struct Sample {
    rgba: [f32; 4],
    z: f32,
    back: f32,
}
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Op {
    Merge,
    Flatten,
    Holdout,
}
pub(crate) fn run(op: Op, a: &Value) -> Result<Value, String> {
    run_inner(op, a).map_err(|e| format!("deep EXR: {e}"))
}
fn run_inner(op: Op, a: &Value) -> Res<Value> {
    let obj = a.as_object().ok_or("expected deep command arguments")?;
    let aux = if op == Op::Holdout {
        "holdout_path"
    } else {
        "other_path"
    };
    let aux_part = if op == Op::Holdout {
        "holdout_part_index"
    } else {
        "other_part_index"
    };
    let aux_route = if op == Op::Holdout {
        "holdout_channels"
    } else {
        "other_channels"
    };
    for k in obj.keys() {
        if ![
            "source_path",
            "source_part_index",
            "source_channels",
            "path",
        ]
        .contains(&k.as_str())
            && (op == Op::Flatten || (k != aux && k != aux_part && k != aux_route))
            && !(op == Op::Merge && (k == "tile_size" || k == "compression"))
        {
            return err("unexpected deep command argument");
        }
    }
    let path = |k: &str| -> Res<&Path> {
        let p = Path::new(
            a.get(k)
                .and_then(Value::as_str)
                .ok_or_else(|| format!("missing {k}"))?,
        );
        if !p.extension().is_some_and(|v| v.eq_ignore_ascii_case("exr")) {
            return err("deep compositor requires .exr paths");
        }
        Ok(p)
    };
    let source = path("source_path")?;
    let dst = path("path")?;
    let other = if op != Op::Flatten {
        Some(path(aux)?)
    } else {
        None
    };
    let dst_id = dst.canonicalize().ok();
    for input in Some(source).into_iter().chain(other) {
        if Some(input.canonicalize()?) == dst_id {
            return err("cannot overwrite a deep source");
        }
    }
    let limits = crate::resource_limits::current();
    // Fixed overhead covers two bounded headers, offsets, width-sized buffers,
    // and a full pixel event sweep. Remaining scratch is row-streamed.
    let fixed = 8 << 20;
    if limits.memory_bytes <= fixed {
        return err("deep EXR needs more than 8 MiB of working memory");
    }
    crate::resource_limits::reserve(fixed as usize)?;
    let cap = ((limits.memory_bytes - fixed) / 256).min(524_288) as usize;
    let band_cap = ((limits.memory_bytes - fixed) / 192).min(4_194_304) as usize;
    let total_limit = limits.max_samples.min(256_000_000) as usize;
    let tile = a
        .get("tile_size")
        .map(|v| -> Res<[usize; 2]> {
            let v = v.as_array().ok_or("tile_size requires two integers")?;
            if v.len() != 2 {
                return err("tile_size requires two integers");
            }
            let parse = |x: &Value| -> Res<usize> {
                Ok(usize::try_from(
                    x.as_u64().ok_or("invalid tile_size dimension")?,
                )?)
            };
            Ok([parse(&v[0])?, parse(&v[1])?])
        })
        .transpose()?;
    let compression: io::OutputCompression = a
        .get("compression")
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()?
        .unwrap_or_default();
    let part = |k: &str| -> Res<Option<usize>> {
        a.get(k)
            .map(|v| {
                usize::try_from(
                    v.as_u64()
                        .ok_or("part index must be a nonnegative integer")?,
                )
                .map_err(|e| e.into())
            })
            .transpose()
    };
    let route = |k: &str| -> Res<Option<io::Route>> {
        a.get(k)
            .map(|v| serde_json::from_value(v.clone()).map_err(|e| e.into()))
            .transpose()
    };
    let source_route = route("source_channels")?;
    let other_route = route(aux_route)?;
    let byte_limit = ((limits.memory_bytes - fixed) / 4).min(128 << 20) as usize;
    let open = |p: &Path, i: Option<usize>, matte: bool, route: Option<&io::Route>| {
        io::Reader::open(
            p,
            i,
            matte,
            route,
            limits.max_pixels,
            total_limit,
            cap,
            band_cap,
            byte_limit,
        )
    };
    let mut main = open(
        source,
        part("source_part_index")?,
        false,
        source_route.as_ref(),
    )?;
    let mut secondary = other
        .map(|p| open(p, part(aux_part)?, op == Op::Holdout, other_route.as_ref()))
        .transpose()?;

    let output = if let Some(b) = &secondary {
        if !main.lay.compatible(&b.lay, op == Op::Holdout) {
            return err("deep EXR display windows, pixel aspect, camera, timeCode or color metadata differ; align and color-manage inputs before compositing");
        }
        // Deep merge and flattened holdout preserve the registered union of
        // the input data windows, including transparent overscan.
        main.lay.union(&b.lay, limits.max_pixels)?
    } else {
        main.lay.clone()
    };
    let deep = op == Op::Merge;
    let dst = dst.to_str().ok_or("invalid output path")?;
    let mut work = 256_000_000usize;
    let mut emitted = 0usize;
    crate::render::staged_output::publish_completed(dst, |stage| -> Result<(), String> {
        let mut process = || -> Res<()> {
            let mut writer = io::Writer::create(stage, &output, deep, tile, band_cap, compression)?;
            for y in 0..output.h {
                crate::guard::check();
                // Recheck against *current* live allocation and process cap,
                // not just the session budget. Output has <2 bins per input
                // sample; allow vec growth, ZIP buffers, the pixel event set
                // and the input rows using the actual row declarations.
                let y = i64::from(output.data[1]) + y as i64;
                let ay = main.input_row(y);
                let by = secondary.as_ref().and_then(|b| b.input_row(y));
                let n = ay.map(|y| main.prepare_row(y)).transpose()?.unwrap_or(0)
                    + secondary
                        .as_mut()
                        .zip(by)
                        .map(|(b, y)| b.prepare_row(y))
                        .transpose()?
                        .unwrap_or(0);
                crate::resource_limits::reserve((1 << 20) + output.w * 64 + n * 196)?;
                let a = ay.map(|y| main.row(y)).transpose()?;
                let b = secondary
                    .as_mut()
                    .zip(by)
                    .map(|(r, y)| r.row(y))
                    .transpose()?;
                let mut out = io::Row {
                    ends: Vec::new(),
                    data: Vec::new(),
                };
                let mut flat = Vec::new();
                if deep {
                    out.ends.reserve(output.w)
                } else {
                    flat.reserve(output.w)
                }
                for x in 0..output.w {
                    if x % 256 == 0 {
                        crate::guard::check();
                    }
                    let x = i64::from(output.data[0]) + x as i64;
                    let mut f = math::Flat::default();
                    let mut per_pixel = 0;
                    math::sweep(
                        main.pixel(a.as_ref(), x),
                        secondary.as_ref().map_or(&[], |r| r.pixel(b.as_ref(), x)),
                        op == Op::Holdout,
                        &mut work,
                        |z, back, bin| {
                            if deep {
                                per_pixel += 1;
                                if per_pixel > PER_PIXEL
                                    || out.data.len() >= cap
                                    || emitted >= total_limit
                                {
                                    return err("deep output exceeds sample limit");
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
                        },
                    )?;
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
            main.unchanged()?;
            if let Some(b) = &secondary {
                b.unchanged()?;
            }
            writer.finish()
        };
        process().map_err(|e| e.to_string())
    })?;
    Ok(
        json!({"path":dst,"format":if tile.is_some(){"deeptile"}else if deep{"deepscanline"}else{"scanlineimage"},"tile_size":tile,"compression":compression.label(),"source_storage":if main.is_tiled(){"deeptile"}else{"deepscanline"},"other_storage":secondary.as_ref().map(|v|if v.is_tiled(){"deeptile"}else{"deepscanline"}),"source_samples":main.samples,"other_samples":secondary.as_ref().map_or(0,|v|v.samples),"output_deep_samples":if deep{Some(emitted)}else{None},"data_window":output.data,"display_window":output.display,"source_channels":main.selected_channels,"source_ignored_channels":main.ignored_channels,"other_channels":secondary.as_ref().map(|v|&v.selected_channels),"other_ignored_channels":secondary.as_ref().map(|v|v.ignored_channels),"source_part_index":main.part_index,"source_part_name":main.part_name,"other_part_index":secondary.as_ref().map(|r|r.part_index),"other_part_name":secondary.as_ref().and_then(|r|r.part_name.as_ref()),"alpha":"associated","color_transform_applied":false,"sample_type":"float32"}),
    )
}
