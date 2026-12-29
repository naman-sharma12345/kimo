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
pub(crate) fn render_verified_object_sequence(
    a: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    io::raw::render_verified_object_sequence(a)
}
pub(crate) fn grade_chromatic_object_sequence(
    a: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    io::raw::grade_chromatic_object_sequence(a)
}
pub(crate) fn grade_deep_delivery_sequence(
    a: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    io::raw::grade_deep_delivery_sequence(a)
}
pub(crate) fn remap_chromatic_density_sequence(
    a: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    io::raw::remap_chromatic_density_sequence(a)
}
pub(crate) fn reweight_chromatic_light_group_sequence(
    a: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    io::raw::reweight_chromatic_light_group_sequence(a)
}
pub(crate) fn partition_chromatic_deep_depth_sequence(
    a: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    io::raw::partition_chromatic_deep_depth_sequence(a)
}
pub(crate) fn assemble_verified_chromatic_multipart_sequence(
    a:&serde_json::Value,
)->Result<serde_json::Value,String>{
    io::raw::assemble_verified_chromatic_multipart_sequence(a)
}
pub(crate) fn chromatic_contribution_sequence(
    a: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    io::raw::chromatic_contribution_sequence(a)
}
pub(crate) fn chromatic_affine_transport(a:&serde_json::Value)->Result<serde_json::Value,String>{io::raw::chromatic_affine_transport(a)}
pub(crate) fn apply_chromatic_affine_transport(a:&serde_json::Value)->Result<serde_json::Value,String>{io::raw::apply_chromatic_affine_transport(a)}
pub(crate) fn chromatic_shutter_exposure(a:&serde_json::Value)->Result<serde_json::Value,String>{io::raw::chromatic_shutter_exposure(a)}
pub(crate) fn chromatic_light_space_shadow(a:&serde_json::Value)->Result<serde_json::Value,String>{io::raw::chromatic_light_space_shadow(a)}
pub(crate) fn chromatic_asset_patch(a:&serde_json::Value)->Result<serde_json::Value,String>{io::raw::chromatic_asset_patch(a)}
pub(crate) fn chromatic_diffuse_texture(a:&serde_json::Value)->Result<serde_json::Value,String>{io::raw::chromatic_diffuse_texture(a)}
pub(crate) fn chromatic_spatial_coverage(a:&serde_json::Value)->Result<serde_json::Value,String>{io::raw::chromatic_spatial_coverage(a)}
pub(crate) fn chromatic_volume(a:&serde_json::Value)->Result<serde_json::Value,String>{io::raw::chromatic_volume(a)}
pub(crate) fn chromatic_group_sequence(
    a: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    io::raw::chromatic_group_sequence(a)
}
pub(crate) fn reweight_light_groups(a: &serde_json::Value) -> Result<serde_json::Value, String> {
    io::raw::reweight_light_groups(a)
}
pub(crate) fn finish_chromatic_sequence(
    a: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    io::raw::finish_chromatic_sequence(a)
}
pub(crate) fn flatten_chromatic_stack(a: &serde_json::Value) -> Result<serde_json::Value, String> {
    io::raw::flatten_chromatic_stack(a)
}
pub(crate) fn merge_chromatic(a: &serde_json::Value) -> Result<serde_json::Value, String> {
    io::raw::merge_chromatic(a)
}
pub(crate) fn composite_chromatic(a: &serde_json::Value) -> Result<serde_json::Value, String> {
    io::raw::composite_chromatic(a)
}
pub(crate) fn flatten_chromatic(a: &serde_json::Value) -> Result<serde_json::Value, String> {
    io::raw::flatten_chromatic(a)
}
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

/// Standard OpenEXR color association: inspect the native layer first,
/// then each enclosing layer. AR/AG/AB wins over A in the same layer,
/// but a nearer scalar A wins over a more distant component channel.
pub(crate) fn has_component_alpha(name: &[u8], exists: impl Fn(&[u8]) -> bool) -> bool {
    let mut end = name.iter().rposition(|b| *b == b'.').map_or(0, |i| i + 1);
    let component = match &name[end..] {
        b"R" => b"AR",
        b"G" => b"AG",
        b"B" => b"AB",
        _ => return false,
    };
    loop {
        let mut n = Vec::with_capacity(end + 2);
        n.extend_from_slice(&name[..end]);
        n.extend_from_slice(component);
        if exists(&n) {
            return true;
        }
        n.truncate(end);
        n.push(b'A');
        if exists(&n) || end == 0 {
            return false;
        }
        end = name[..end - 1]
            .iter()
            .rposition(|b| *b == b'.')
            .map_or(0, |i| i + 1);
    }
}
/// A conventional component alpha is not the one common scalar opacity.
pub(crate) fn scalar_opacity_has_components(name: &[u8], exists: impl Fn(&[u8]) -> bool) -> bool {
    let end = name.iter().rposition(|b| *b == b'.').map_or(0, |i| i + 1);
    match &name[end..] {
        b"AR" | b"AG" | b"AB" => true,
        b"A" => [b"AR" as &[u8], b"AG", b"AB"].into_iter().any(|suffix| {
            let mut n = name[..end].to_vec();
            n.extend_from_slice(suffix);
            exists(&n)
        }),
        _ => false,
    }
}

#[cfg(test)]
mod component_alpha_tests {
    use super::*;
    #[test]
    fn component_alpha_prefers_own_layer_then_nearest_parent_and_not_arbitrary_utility() {
        let names = [
            b"AR".as_slice(),
            b"AG",
            b"L.A",
            b"L.inner.AG",
            b"L.inner.G",
            b"L.inner.R",
            b"R",
        ];
        let has = |name: &[u8]| names.contains(&name);
        assert!(has_component_alpha(b"R", has));
        assert!(has_component_alpha(b"L.inner.G", has));
        assert!(!has_component_alpha(b"L.inner.R", has)); // L.A closer than base AR
        assert!(!has_component_alpha(b"L.inner.utility", has));
        assert!(scalar_opacity_has_components(b"AR", has));
        assert!(scalar_opacity_has_components(b"A", has));
        assert!(!scalar_opacity_has_components(b"L.A", has));
    }
}
