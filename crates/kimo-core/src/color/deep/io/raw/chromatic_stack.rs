//! Direct reviewed multi-plate component-alpha optical solve. Preserve the
//! original homogeneous optical densities and point multiplicity across
//! plates until the final FLOAT output. Unlike native sample union, overlap
//! is supported; unlike flat OVER, depths are not discarded per input.
use super::super::super::{math, PER_PIXEL};
use super::super::flat_aov::{FlatAovChannel, FlatAovWriter};
use super::chromatic::{Optical, OUTPUT, PROFILE, TAG};
use super::chromatic_merge::{validate_plates, Bounds, Plate, ReviewedInputs, MAX_INPUTS};
use super::chromatic_over::{digest_file, path_ok, ALPHA_TAG, ALPHA_VALUE};
use super::*;

const MAX_WORK: usize = 512_000_000;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    plates: Vec<Plate>,
    path: PathBuf,
    association: String,
    overlap_model: String,
    coincident_points: String,
}

#[derive(Clone, Copy)]
struct OpticalRecord {
    values: [f32; 7], // A, AB, AG, AR, B, G, R
    z: f32,
    back: f32,
}
#[derive(Default)]
struct Stats {
    points: u64,
    volumes: u64,
    max_pixel_samples: usize,
}
fn pixel(
    rows: &[RawRow],
    channels: &[Channel],
    x: usize,
    records: &mut Vec<OpticalRecord>,
    sweep: &mut Vec<Sample>,
    work: &mut usize,
    stats: &mut Stats,
) -> Res<[f32; 7]> {
    let n: usize = rows
        .iter()
        .map(|r| {
            let (lo, hi) = r.from_to(x, 1);
            hi - lo
        })
        .sum();
    if n > PER_PIXEL {
        return err("combined reviewed chromatic pixel exceeds 4096 samples");
    }
    // Charge all source visits and the four independent two-event sorts,
    // even for empty/point-only pixels. Inherited optical sweep additionally
    // charges every active sample on every positive-length segment.
    let log = if n > 1 {
        usize::BITS as usize - (2 * n - 1).leading_zeros() as usize
    } else {
        0
    };
    let cost = rows.len() + 9 * n + 4 * (1 + n * (4 + 2 * log));
    *work = work
        .checked_sub(cost)
        .ok_or("chromatic stack combined optical work limit exceeded")?;
    stats.max_pixel_samples = stats.max_pixel_samples.max(n);
    records.clear();
    for row in rows {
        let (lo, hi) = row.from_to(x, 1);
        for j in lo..hi {
            if j % 1024 == 0 {
                crate::guard::check();
            }
            let mut values = [0.; 7];
            for (k, v) in values.iter_mut().enumerate() {
                *v = Optical::value(channels, row, k, j)?;
                if k < 4 && !(0. ..=1.).contains(v) {
                    return err("deep component/general opacity outside [0,1]");
                }
            }
            let z = Optical::value(channels, row, 7, j)?;
            let back = if channels.len() == 9 {
                Optical::value(channels, row, 8, j)?
            } else {
                z
            };
            if z < 0. || back < z {
                return err("deep chromatic requires nonnegative front depth and ZBack >= Z");
            }
            if z == back {
                stats.points += 1;
            } else {
                stats.volumes += 1;
            }
            // All original values, including hidden colors, are validated
            // before any optical sweep. No alpha-dependent data rejection.
            records.push(OpticalRecord { values, z, back });
        }
    }
    let mut out = [0.; 7];
    for component in 0..4 {
        sweep.clear();
        for s in records.iter() {
            let color = if component == 0 {
                0.
            } else {
                s.values[component + 3]
            };
            sweep.push(Sample {
                rgba: [color, 0., 0., s.values[component]],
                z: s.z,
                back: s.back,
            });
        }
        let mut flat = math::Flat::default();
        math::sweep_stack(&[(sweep.as_slice(), false)], work, |_, _, bin| {
            flat.add(&bin);
            Ok(())
        })?;
        let v = flat.finish()?;
        out[component] = v[3];
        if component != 0 {
            out[component + 3] = v[0];
        }
    }
    Ok(out)
}
pub(super) fn run(a: &Value) -> Result<Value, String> {
    inner(a).map_err(|e| format!("reviewed chromatic deep stack: {e}"))
}
fn inner(a: &Value) -> Res<Value> {
    let mut r: Request = serde_json::from_value(a.clone())?;
    let count = r.plates.len();
    if !(2..=MAX_INPUTS).contains(&count)
        || !path_ok(&r.path)
        || r.association != "component_associated_scene_linear"
        || r.overlap_model != "homogeneous_optical_depth"
        || r.coincident_points != "simultaneous_optical_samples"
    {
        return err("chromatic stack requires 2..8 reviewed .exr plates, explicit component association, homogeneous optical-depth overlap and simultaneous-point semantics");
    }
    validate_plates(&r.plates)?;
    // The common medium's optical semantics do not depend on plate request
    // order. Canonically order the *reviewed original bytes* so compensated
    // f64 accumulation and tie event ordering are deterministic even across
    // input permutations. Equal digests mean equal complete input bytes;
    // distinct reviewed paths still count as separate original multiplicity.
    r.plates.sort_by(|a, b| a.sha256.cmp(&b.sha256));
    let bounds = Bounds::new(count)?;
    let dst = r
        .path
        .to_str()
        .ok_or("invalid chromatic stack destination path")?;
    crate::render::staged_output::publish_new(dst,|stage| {
        let process=|| -> Res<Value> {
            let mut reviewed=ReviewedInputs::open(stage,&r.plates,&bounds)?;
            let layout=reviewed.readers[0].source.lay.clone();
            let channels=reviewed.readers[0].output_channels.clone();
            let stride:usize=channels.iter().map(|c|c.size).sum();
            let total=reviewed.total_samples;
            let mut attrs=layout.meta.clone();
            attrs.insert(TAG.to_vec(),(b"string".to_vec(),PROFILE.to_vec()));
            attrs.insert(ALPHA_TAG.to_vec(),(b"string".to_vec(),ALPHA_VALUE.to_vec()));
            let fields: Vec<_>=OUTPUT.iter().map(|n|FlatAovChannel {
                name:n.to_string(),p_linear:n.starts_with("A")
            }).collect();
            let mut writer=FlatAovWriter::create(stage,&layout,&fields,attrs)?;
            let scratch=(1u64<<20)+layout.w as u64*7*8+PER_PIXEL as u64*512;
            let mut records=Vec::new();
            let mut sweeps=Vec::new();
            let mut work=MAX_WORK;
            let mut stats=Stats::default();
            for y in 0..layout.h {
                crate::guard::check();
                let plan=reviewed.readers.iter().try_fold(
                    reviewed.retained+writer.retained()+scratch,
                    |n,reader|n.checked_add(reader.plan(y)).ok_or("chromatic stack strip memory overflow")
                )?;
                if plan>bounds.available {
                    return err("aggregate chromatic stack input/output strips and optical scratch exceed memory budget");
                }
                crate::resource_limits::reserve(usize::try_from(bounds.fixed+plan)?)?;
                let rows:Vec<_>=reviewed.readers.iter_mut().map(|reader|reader.row(y)).collect::<Res<_>>()?;
                let row_samples:usize=rows.iter().map(RawRow::n).sum();
                if row_samples>bounds.cap || row_samples.saturating_mul(stride)>bounds.bytes {
                    return err("aggregate chromatic stack row exceeds sample/byte limit");
                }
                let mut planes:Vec<Vec<f32>>=(0..7).map(|_|Vec::with_capacity(layout.w)).collect();
                for x in 0..layout.w {
                    if x%256==0 {crate::guard::check();}
                    let v=pixel(&rows,&channels,x,&mut records,&mut sweeps,&mut work,&mut stats)?;
                    for (dst,v) in planes.iter_mut().zip(v) {dst.push(v);}
                }
                writer.row(&planes)?;
            }
            if stats.points+stats.volumes!=total {
                return err("chromatic stack did not consume every declared optical sample");
            }
            writer.finish()?;
            let (_,output_sha)=digest_file(Path::new(stage),None)?;
            reviewed.finish(&r.plates)?;
            Ok(json!({
                "path":dst,"sha256":output_sha,"format":"scanlineimage","channel_type":"FLOAT","channels":OUTPUT,
                "inputs":count,"source_samples":total,"point_samples":stats.points,"volume_samples":stats.volumes,
                "max_combined_pixel_samples":stats.max_pixel_samples,
                "data_window":layout.data,"display_window":layout.display,"registered_metadata_preserved":true,
                "reviewed_snapshot_and_final_source_sha_verified":true,
                "overlap_model":"homogeneous_optical_depth","coincident_points":"simultaneous_optical_samples",
                "input_accumulation_order":"canonical_reviewed_sha256","intermediate_flat_or_tidy_rounding":false,
                "alpha_mode":"component_associated","scalar_A_policy":"independent_general_opacity_not_an_RGB_compositing_matte",
                "associated_pairs":[["R","AR"],["G","AG"],["B","AB"]],"color_transform_applied":false,
                "standard_scalar_rgba_over_compatible":false,"charged_work_units":MAX_WORK-work
            }))
        };
        process().map_err(|e|e.to_string())
    }).map_err(Into::into)
}
