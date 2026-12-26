//! Physically defined density/radiance remap of explicitly associated passes.
//! Keep native per-sample depth, identity and all unedited utility bits.
//! No unpremultiplication, point coverage inference or opaque-sample removal.
use super::*;
#[derive(Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Role {
    #[default]
    Beauty,
    Holdout,
}
#[derive(Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Scope {
    #[default]
    VolumesOnly,
    AllSamples,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pass {
    r: String,
    g: String,
    b: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_path: PathBuf,
    source_part_index: Option<usize>,
    path: PathBuf,
    opacity_channel: String,
    #[serde(default)]
    color_passes: Vec<Pass>,
    #[serde(default)]
    role: Role,
    #[serde(default)]
    scope: Scope,
    density_scale: f64,
    #[serde(default)]
    metadata_keys: Vec<String>,
    tile_size: Option<[usize; 2]>,
}
struct Edit {
    alpha: usize,
    z: usize,
    back: Option<usize>,
    indices: Vec<usize>,
    output: Vec<Channel>,
    promoted: Vec<String>,
    stride: usize,
}
fn find(ch: &[Channel], name: &str) -> Res<usize> {
    ch.iter()
        .position(|c| c.name == name.as_bytes())
        .ok_or_else(|| format!("missing selected deep density channel {name}").into())
}
fn float_channel(ch: &[Channel], i: usize) -> Res<()> {
    if ch[i].kind == 1 || ch[i].kind == 2 {
        Ok(())
    } else {
        err("deep density opacity, associated RGB and depth must be HALF or FLOAT")
    }
}
fn edit_spec(r: &Request, reader: &RawReader) -> Res<Edit> {
    let ch = &reader.output_channels;
    let alpha = find(ch, &r.opacity_channel)?;
    let z = find(ch, "Z")?;
    let back = ch.iter().position(|c| c.name == b"ZBack");
    for i in [Some(alpha), Some(z), back].into_iter().flatten() {
        float_channel(ch, i)?;
    }
    if alpha == z || back == Some(alpha) {
        return err("selected opacity cannot be the physical depth channel");
    }
    if r.role == Role::Beauty {
        if !(1..=8).contains(&r.color_passes.len()) {
            return err("beauty density remap requires 1..8 declared associated RGB triples");
        }
        if let Some((_, tag)) = reader.source.lay.meta.get(b"colorInteropID".as_slice()) {
            if !tag.starts_with(b"lin_") || !tag.ends_with(b"_scene") {
                return err("beauty density remap requires declared scene-linear color, not a data/display/nonlinear Color Interop ID");
            }
        }
    } else {
        if !r.color_passes.is_empty() {
            return err("holdout density remap accepts no associated RGB pass");
        }
        // Refuse leaving obvious corresponding RGB unassociated with a
        // modified alpha. Extract an A/Z-only matte first, or use beauty
        // with every corresponding associated RGB triple explicitly named.
        let prefix = if r.opacity_channel == "A" {
            Some("")
        } else {
            r.opacity_channel
                .strip_suffix(".A")
                .map(|s| &r.opacity_channel[..s.len() + 1])
        };
        if let Some(prefix) = prefix {
            if ["R", "G", "B"].iter().any(|c| {
                ch.iter()
                    .any(|p| p.name == format!("{prefix}{c}").as_bytes())
            }) {
                return err("holdout density has corresponding RGB channels; extract the matte or declare associated beauty passes");
            }
        }
    }
    let mut indices = vec![alpha];
    let mut distinct = BTreeSet::new();
    distinct.insert(alpha);
    for pass in &r.color_passes {
        for name in [&pass.r, &pass.g, &pass.b] {
            let i = find(ch, name)?;
            float_channel(ch, i)?;
            if i == z || back == Some(i) || !distinct.insert(i) {
                return err(
                    "associated deep density channels must be distinct and not be physical depth",
                );
            }
            indices.push(i);
        }
    }
    let mut output = ch.clone();
    let mut promoted = Vec::new();
    if r.density_scale != 1. {
        for &i in &indices {
            if output[i].kind == 1 {
                promoted.push(String::from_utf8_lossy(&output[i].name).into_owned());
                output[i].kind = 2;
                output[i].size = 4;
            }
        }
    }
    let stride = output.iter().map(|c| c.size).sum();
    Ok(Edit {
        alpha,
        z,
        back,
        indices,
        output,
        promoted,
        stride,
    })
}
fn read_float(row: &RawRow, channels: &[Channel], i: usize, j: usize) -> Res<f64> {
    let c = &channels[i];
    let b = &row.planes[i][j * c.size..(j + 1) * c.size];
    let v = match c.kind {
        1 => f16::from_bits(u16::from_le_bytes(b.try_into()?)).to_f32(),
        2 => f32::from_le_bytes(b.try_into()?),
        _ => return err("deep density selected a non-floating channel"),
    };
    if v.is_finite() {
        Ok(f64::from(v))
    } else {
        err("nonfinite selected deep density sample")
    }
}
fn remap(a: f64, d: f64) -> (f64, f64) {
    // Analytic continuation from homogeneous Beer-Lambert absorption.
    // Pure emission has zero extinction but scales emissivity with density.
    if d == 0. {
        return (0., 0.);
    }
    if a == 0. {
        return (0., d);
    }
    if a == 1. {
        return (1., 1.);
    }
    let b = -((-a).ln_1p() * d).exp_m1();
    (b, b / a)
}
#[derive(Default)]
struct Stats {
    volumes: usize,
    points: usize,
    affected: usize,
}
fn edit_row(
    mut row: RawRow,
    ch: &[Channel],
    edit: &Edit,
    r: &Request,
    stats: &mut Stats,
) -> Res<RawRow> {
    let identity = r.density_scale == 1.;
    let n = row.n();
    let mut planes: Vec<Vec<u8>> = if identity {
        Vec::new()
    } else {
        edit.indices
            .iter()
            .map(|_| Vec::with_capacity(n * 4))
            .collect()
    };
    for j in 0..n {
        if j % 4096 == 0 {
            crate::guard::check();
        }
        let z = read_float(&row, ch, edit.z, j)?;
        let back = edit
            .back
            .map(|i| read_float(&row, ch, i, j))
            .transpose()?
            .unwrap_or(z);
        if z < 0. || back < 0. {
            return err("negative selected deep density depth");
        }
        let a = read_float(&row, ch, edit.alpha, j)?;
        if !(0. ..=1.).contains(&a) {
            return err("deep density opacity outside [0,1]");
        }
        let volume = back > z;
        if volume {
            stats.volumes += 1;
        } else {
            stats.points += 1;
        }
        let apply = !identity && (volume || r.scope == Scope::AllSamples);
        if apply {
            stats.affected += 1;
        }
        let (new_a, scale) = if apply {
            remap(a, r.density_scale)
        } else {
            (a, 1.)
        };
        for (k, &i) in edit.indices.iter().enumerate() {
            let v = if i == edit.alpha {
                new_a
            } else {
                read_float(&row, ch, i, j)? * scale
            };
            // No replacement of nonfinite values, clipping or display mapping.
            let out = v as f32;
            if !out.is_finite() {
                return err("deep density radiance exceeds finite float32 range");
            }
            if !identity {
                planes[k].extend_from_slice(&out.to_le_bytes());
            }
        }
    }
    if !identity {
        for (&i, plane) in edit.indices.iter().zip(planes) {
            row.planes[i] = plane;
        }
    }
    Ok(row)
}
fn path_ok(p: &Path) -> Res<()> {
    if p.extension().is_some_and(|v| v.eq_ignore_ascii_case("exr")) {
        Ok(())
    } else {
        err("deep density remap requires .exr paths")
    }
}
pub fn run(a: &Value) -> Result<Value, String> {
    inner(a).map_err(|e| format!("deep density: {e}"))
}
fn inner(a: &Value) -> Res<Value> {
    let r: Request = serde_json::from_value(a.clone())?;
    path_ok(&r.source_path)?;
    path_ok(&r.path)?;
    if Some(r.source_path.canonicalize()?) == r.path.canonicalize().ok() {
        return err("cannot overwrite deep density source");
    }
    if !r.density_scale.is_finite() || !(0. ..=64.).contains(&r.density_scale) {
        return err("density_scale must be finite within [0,64]");
    }
    let limits = crate::resource_limits::current();
    let memory = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64);
    let fixed = 8u64 << 20;
    let available = memory
        .checked_sub(fixed)
        .ok_or("insufficient deep density memory")?;
    if available == 0 {
        return err("insufficient deep density memory");
    }
    crate::resource_limits::reserve(fixed as usize)?;
    let cap = (available / 256).min(524_288) as usize;
    let band = (available / 192).min(4_194_304) as usize;
    let total = limits.max_samples.min(256_000_000) as usize;
    let bytes = (available / 4).min(128 << 20) as usize;
    let source = Reader::open_impl(
        &r.source_path,
        r.source_part_index,
        false,
        None,
        limits.max_pixels,
        total,
        cap,
        band,
        bytes,
        true,
    )?;
    let mut reader = RawReader::new(source, None)?;
    let edit = edit_spec(&r, &reader)?;
    if reader
        .source
        .declared_samples()
        .checked_mul(edit.stride as u64)
        .is_none_or(|n| n > (16u64 << 30))
    {
        return err("promoted deep density output exceeds decoded-byte limit");
    }
    let attrs = metadata(&reader, true, &r.metadata_keys)?;
    let layout = reader.source.lay.clone();
    let dst = r.path.to_str().ok_or("invalid deep density output path")?;
    let mut stats = Stats::default();
    let mut emitted = 0usize;
    crate::render::staged_output::publish_completed(dst, |stage| {
        let process = || -> Res<()> {
            let mut writer = RawWriter::create(
                stage,
                &layout,
                &edit.output,
                attrs,
                r.tile_size,
                band,
                bytes,
            )?;
            for y in 0..layout.h {
                crate::guard::check();
                let plan = reader.source.retained_chunks_bytes() as u64
                    + reader.plan(y)
                    + writer.retained();
                if plan > available {
                    return err("deep density input/output strips exceed memory budget");
                }
                let row = reader.row(y)?;
                let scratch = if r.density_scale == 1. {
                    0
                } else {
                    (1u64 << 20) + row.n() as u64 * edit.indices.len() as u64 * 8
                };
                if plan.checked_add(scratch).is_none_or(|n| n > available) {
                    return err("deep density transformed row exceeds memory budget");
                }
                crate::resource_limits::reserve(usize::try_from(scratch)?)?;
                let row = edit_row(row, &reader.output_channels, &edit, &r, &mut stats)?;
                emitted = emitted
                    .checked_add(row.n())
                    .ok_or("deep density sample overflow")?;
                if emitted > total {
                    return err("deep density output exceeds sample limit");
                }
                writer.row(row)?;
            }
            if reader.source.samples as u64 != reader.source.declared_samples()
                || reader.source.samples != emitted
            {
                return err("deep density did not retain every original sample");
            }
            reader.source.unchanged()?;
            writer.finish()
        };
        process().map_err(|e| e.to_string())
    })?;
    let selected: Vec<_> = edit
        .indices
        .iter()
        .map(|&i| String::from_utf8_lossy(&edit.output[i].name).into_owned())
        .collect();
    Ok(
        json!({"path":dst,"format":if r.tile_size.is_some(){"deeptile"}else{"deepscanline"},"tile_size":r.tile_size,
        "source_part_index":reader.source.part_index,"source_part_name":reader.source.part_name,
        "source_samples":reader.source.samples,"output_deep_samples":emitted,"volume_samples":stats.volumes,"point_samples":stats.points,
        "density_remapped_samples":stats.affected,"density_scale":r.density_scale,"opacity_channel":r.opacity_channel,
        "role":if r.role==Role::Beauty{"beauty"}else{"holdout"},"scope":if r.scope==Scope::VolumesOnly{"volumes_only"}else{"all_samples"},
        "edited_pass_channels":selected,"promoted_half_channels":edit.promoted,"identity":r.density_scale==1.,
        "source_channel_count":reader.output_channels.len(),"native_unedited_channels":reader.output_channels.len()-edit.indices.len(),
        "sample_order_preserved":true,"native_depth_and_auxiliary_bits_preserved":true,
        "data_window":layout.data,"display_window":layout.display,"copied_custom_metadata":r.metadata_keys,
        "physical_model":"homogeneous_optical_density_associated_radiance"}),
    )
}
