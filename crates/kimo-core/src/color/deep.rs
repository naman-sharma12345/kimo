//! Registered, scene-linear deep EXR preprocessing. No fallback to a flat Z pass.
#[path = "deep/io.rs"]
mod io;
#[path = "deep/math.rs"]
mod math;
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
    for k in obj.keys() {
        if k != "source_path" && k != "path" && (op == Op::Flatten || k != aux) {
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
    let total_limit = limits.max_samples.min(256_000_000) as usize;
    let open = |p: &Path| io::Reader::open(p, limits.max_pixels, total_limit, cap);
    let mut main = open(source)?;
    let mut secondary = other.map(open).transpose()?;
    if secondary.as_ref().is_some_and(|r| r.lay != main.lay) {
        return err("deep EXR windows, pixel aspect, camera or color metadata differ; align and color-manage inputs before compositing");
    }
    let deep = op == Op::Merge;
    let dst = dst.to_str().ok_or("invalid output path")?;
    let mut work = 256_000_000usize;
    let mut emitted = 0usize;
    crate::render::staged_output::publish_completed(dst, |stage| -> Result<(), String> {
        let mut process = || -> Res<()> {
            let mut writer = io::Writer::create(stage, &main.lay, deep)?;
            for y in 0..main.lay.h {
                crate::guard::check();
                // Recheck against *current* live allocation and process cap,
                // not just the session budget. Output has <2 bins per input
                // sample; allow vec growth, ZIP buffers, the pixel event set
                // and the input rows using the actual row declarations.
                let n = main.row_samples(y) + secondary.as_ref().map_or(0, |r| r.row_samples(y));
                crate::resource_limits::reserve((1 << 20) + main.lay.w * 64 + n * 196)?;
                let a = main.row(y)?;
                let b = secondary.as_mut().map(|r| r.row(y)).transpose()?;
                let mut out = io::Row {
                    ends: Vec::new(),
                    data: Vec::new(),
                };
                let mut flat = Vec::new();
                if deep {
                    out.ends.reserve(main.lay.w)
                } else {
                    flat.reserve(main.lay.w)
                }
                for x in 0..main.lay.w {
                    if x % 256 == 0 {
                        crate::guard::check();
                    }
                    let mut f = math::Flat::default();
                    let mut per_pixel = 0;
                    math::sweep(
                        a.pixel(x),
                        b.as_ref().map_or(&[], |r| r.pixel(x)),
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
                    writer.deep_row(&out)?;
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
        json!({"path":dst,"format":if deep{"deepscanline"}else{"scanlineimage"},"source_samples":main.samples,"other_samples":secondary.as_ref().map_or(0,|v|v.samples),"output_deep_samples":if deep{Some(emitted)}else{None},"data_window":main.lay.data,"display_window":main.lay.display,"alpha":"associated","color_transform_applied":false,"sample_type":"float32"}),
    )
}
