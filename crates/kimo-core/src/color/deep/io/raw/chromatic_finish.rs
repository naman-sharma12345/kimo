//! Opaque editorial finishing from reviewed component-associated optical
//! transport. Arbitrary colored transmission is never renamed scalar RGBA:
//! prove all four alphas exactly opaque, or explicitly resolve against an
//! independently reviewed ordinary opaque picture in the identical basis.
use super::super::flat_aov::{FlatAovChannel, FlatAovWriter};
use super::chromatic::{PROFILE, TAG};
use super::chromatic_merge::{Plate, Snapshot};
use super::chromatic_over::{
    digest_file, hash_ok, path_ok, read_single_flat_header, same_stamp, Input, ALPHA_TAG,
};
use super::*;
use crate::deps::Sha256;
use crate::ext::verified_exr_sequence::output_package::{OutputSequence, SequencePackageSpec};

const MAX_INPUT_BYTES: u64 = 4 << 30;
const MAX_PIXEL_VISITS: u64 = 64_000_000;
const BEAUTY: [&str; 4] = ["A", "B", "G", "R"];
const COLOR_IDS: [&[u8]; 5] = [
    b"lin_rec709_scene",
    b"lin_rec2020_scene",
    b"lin_p3d65_scene",
    b"lin_ap1_scene",
    b"lin_ap0_scene",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rate {
    num: i64,
    den: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Background {
    path: PathBuf,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    frame: i64,
    source_path: PathBuf,
    sha256: String,
    opaque_background: Option<Background>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    output_dir: PathBuf,
    width: u32,
    height: u32,
    first_frame: i64,
    rate: Rate,
    gamut: usize,
    reference_white_nits: f64,
    frames: Vec<Job>,
}

struct Pin {
    canonical: PathBuf,
    sha256: String,
    stamp: Metadata,
}
type Pins = BTreeMap<PathBuf, Pin>;

/// Resolve reviewed originals once, and reject a changing alias rather than
/// accidentally finishing the next frame from a redirected input path.
fn canonical(path: &Path, sha: &str) -> Res<PathBuf> {
    if !path.is_absolute()
        || path.to_str().is_none_or(|s| s.len() > 4096)
        || !path_ok(path)
        || !hash_ok(sha)
        || !std::fs::symlink_metadata(path)?.file_type().is_file()
    {
        return err("finishing requires a real absolute local .exr file and lowercase full SHA256");
    }
    Ok(path.canonicalize()?)
}
fn remember(
    pins: &mut Pins,
    requested: &Path,
    resolved: &Path,
    sha: &str,
    stamp: Metadata,
) -> Res<()> {
    if let Some(old) = pins.get(requested) {
        if old.canonical != resolved || old.sha256 != sha || !same_stamp(&old.stamp, &stamp) {
            return err("inconsistent repeated reviewed original or original changed during sequence finishing");
        }
    } else {
        pins.insert(
            requested.to_owned(),
            Pin {
                canonical: resolved.to_owned(),
                sha256: sha.to_owned(),
                stamp,
            },
        );
    }
    Ok(())
}
fn final_verify(pins: &Pins) -> Res<()> {
    // Not merely an initial/last-frame stamp check. Every original actually
    // used in the sequence must still resolve to its reviewed bytes before
    // the atomic package publication. Repeated source paths hash only once.
    for (requested, pin) in pins {
        crate::guard::check();
        if canonical(requested, &pin.sha256)? != pin.canonical {
            return err("reviewed original path changed before sequence publication");
        }
        let (now, sha) = digest_file(&pin.canonical, Some(pin.stamp.len()))?;
        if sha != pin.sha256 || !same_stamp(&pin.stamp, &now) {
            return err("reviewed original changed before sequence publication");
        }
    }
    Ok(())
}
fn explicit_layout(layout: &Layout, spec: SequencePackageSpec) -> Res<()> {
    if (layout.w, layout.h) != (spec.width as usize, spec.height as usize)
        || layout.data != layout.display
        || layout.data[..2] != [0, 0]
        || layout.meta.keys().any(|k| {
            ![
                b"pixelAspectRatio".as_slice(),
                b"screenWindowWidth",
                b"screenWindowCenter",
                b"chromaticities",
                b"whiteLuminance",
                b"adoptedNeutral",
                b"colorInteropID",
                b"ocioColorSpace",
                b"oiio:ColorSpace",
            ]
            .contains(&k.as_slice())
        })
    {
        return err("finished sequence requires full origin-zero registered raster and no unsupported view/camera/time metadata");
    }
    let a = &layout.meta;
    let f = |key: &[u8]| -> Res<f32> {
        Ok(f32::from_le_bytes(fixed(a, key, b"float", 4)?.try_into()?))
    };
    let center = fixed(a, b"screenWindowCenter", b"v2f", 8)?;
    if f(b"pixelAspectRatio")? != 1.
        || f(b"screenWindowWidth")? != 1.
        || f32::from_le_bytes(center[..4].try_into()?) != 0.
        || f32::from_le_bytes(center[4..].try_into()?) != 0.
    {
        return err("finished sequence requires centered square-pixel registration");
    }
    let (ty, id) = a
        .get(b"colorInteropID".as_slice())
        .ok_or("missing explicit scene-linear Color Interop ID")?;
    if ty != b"string" || id.as_slice() != COLOR_IDS[spec.gamut] {
        return err("finished sequence original color basis disagrees with declared gamut");
    }
    let raw = fixed(a, b"chromaticities", b"chromaticities", 32)?;
    let (primaries, white) = crate::color::managed::chroma(spec.gamut);
    let expected = [
        primaries[0][0],
        primaries[0][1],
        primaries[1][0],
        primaries[1][1],
        primaries[2][0],
        primaries[2][1],
        white[0],
        white[1],
    ];
    // Same known-basis admission precision as native verified EXR sequence
    // reader. Every accepted input's actual attribute bytes must ALSO agree
    // exactly with each other, below; no conversion or metadata invention.
    if raw
        .chunks_exact(4)
        .zip(expected)
        .any(|(b, v)| (f64::from(f32::from_le_bytes(b.try_into().unwrap())) - v).abs() > 1e-6)
        || (f64::from(f(b"whiteLuminance")?) - spec.reference_white_nits).abs()
            > spec.reference_white_nits * 1e-6
    {
        return err("finished sequence requires explicit matching scene-linear chromaticities and reference white");
    }
    if let Some((_, xy)) = a.get(b"adoptedNeutral".as_slice()) {
        if xy
            .chunks_exact(4)
            .zip(white)
            .any(|(b, v)| (f64::from(f32::from_le_bytes(b.try_into().unwrap())) - v).abs() > 1e-6)
        {
            return err("finished sequence adoptedNeutral conflicts with declared working white");
        }
    }
    Ok(())
}
fn opaque_header(a: &Attrs, expected: &Layout, spec: SequencePackageSpec) -> Res<&'static str> {
    if a.contains_key(TAG) {
        return err(
            "opaque background must be ordinary scene-linear RGB(A), not tagged component opacity",
        );
    }
    let (data, w, h) = geom(
        fixed(a, b"dataWindow", b"box2i", 16)?,
        crate::resource_limits::current().max_pixels,
    )?;
    let (display, _, _) = geom(
        fixed(a, b"displayWindow", b"box2i", 16)?,
        crate::resource_limits::current().max_pixels,
    )?;
    let layout = registered_layout(a, data, display, w, h)?;
    explicit_layout(&layout, spec)?;
    if layout != *expected {
        return err(
            "opaque background differs from the exact registered chromatic color/raster metadata",
        );
    }
    // Decode ordinary lossless source via the existing native registered
    // sequence reader. This raw header inspection additionally binds every
    // retained physical metadata byte; no unknown projection or utility
    // metadata may disappear behind the decoder's ordinary RGBA bridge.
    for key in a.keys() {
        if !layout.meta.contains_key(key)
            && ![
                b"channels".as_slice(),
                b"dataWindow",
                b"displayWindow",
                b"compression",
                b"lineOrder",
                b"type",
                b"chunkCount",
                b"tiles",
                b"version",
                b"name",
                b"comments",
                b"framesPerSecond",
                ALPHA_TAG,
                b"kimoTimelineFrame",
                b"kimoTimelineSeconds",
                b"kimoProjectFps",
                b"kimoPlateFrame",
                b"kimoPlateRateNum",
                b"kimoPlateRateDen",
            ]
            .contains(&key.as_slice())
        {
            return err("opaque background has unsupported extra header metadata");
        }
    }
    let (kind, ch) = a
        .get(b"channels".as_slice())
        .ok_or("missing opaque background channels")?;
    if kind != b"chlist" {
        return err("invalid opaque background channel declaration");
    }
    let mut data = ch.as_slice();
    let mut names = Vec::new();
    loop {
        let n = cstring(&mut data, 31)?;
        if n.is_empty() {
            break;
        }
        if names.len() >= 4 || i32::from_le_bytes(bytes(&mut data)?) != 2 {
            return err("opaque background requires exactly ordinary FLOAT RGB or RGBA");
        }
        let flags = bytes::<4>(&mut data)?;
        if flags[0] > 1
            || flags[1..] != [0; 3]
            || i32::from_le_bytes(bytes(&mut data)?) != 1
            || i32::from_le_bytes(bytes(&mut data)?) != 1
        {
            return err("opaque background requires valid unit-sampled FLOAT channel declarations");
        }
        names.push(n);
    }
    if !data.is_empty() {
        return err("invalid opaque background channel table");
    }
    let list: Vec<&[u8]> = names.iter().map(Vec::as_slice).collect();
    let has_alpha = if list == [b"B".as_slice(), b"G", b"R"] {
        false
    } else if list == [b"A".as_slice(), b"B", b"G", b"R"] {
        true
    } else {
        return err("opaque background requires exactly ordinary FLOAT RGB or RGBA");
    };
    match (has_alpha, a.get(ALPHA_TAG)) {
        (false, None) => Ok("opaque"),
        (true, None) => Ok("straight"),
        (true, Some((t, v))) if t == b"string" && v == b"straight" => Ok("straight"),
        (true, Some((t, v))) if t == b"string" && v == b"associated" => Ok("associated"),
        _ => err("opaque background has incompatible alpha convention"),
    }
}
fn background(
    job: &Background,
    frame: i64,
    spec: SequencePackageSpec,
    layout: &Layout,
    scratch: &Path,
    pins: &mut Pins,
    budget: &mut u64,
) -> Res<crate::effects::Frame> {
    let path = canonical(&job.path, &job.sha256)?;
    let plate = Plate {
        source_path: path.clone(),
        sha256: job.sha256.clone(),
    };
    let snapshot = Snapshot::copy(&plate, scratch.to_owned(), budget)?;
    let attrs = read_single_flat_header(&mut BufReader::new(File::open(&snapshot.path)?), true)?;
    let alpha = opaque_header(&attrs, layout, spec)?;
    let s = crate::color::exr_channels::SequenceFrameSpec {
        dims: (spec.width as usize, spec.height as usize),
        gamut: spec.gamut,
        white: spec.reference_white_nits,
        sample: exr::meta::attribute::SampleType::F32,
        alpha,
        source_frame: frame,
        rate: (spec.rate_num, spec.rate_den),
    };
    let picture = crate::color::exr_channels::verified_sequence_frame(
        &snapshot.path,
        &s,
        usize::try_from(crate::resource_limits::current().memory_bytes).unwrap_or(usize::MAX),
    )?;
    // The ordinary decoder must have consumed the exact privately copied
    // reviewed original, including compressed/tiled payloads. Check both
    // snapshot and current original, not only cached stat fields.
    snapshot.verify(&plate)?;
    remember(pins, &job.path, &path, &job.sha256, snapshot.stamp.clone())?;
    std::fs::remove_file(&snapshot.path)?;
    Ok(picture)
}
fn finish_pixel(source: [f32; 7], background: Option<&[f32]>) -> Res<[f32; 4]> {
    if source.iter().any(|v| !v.is_finite()) || source[..4].iter().any(|v| !(0. ..=1.).contains(v))
    {
        return err("chromatic finish requires finite associated RGB and every opacity in [0,1]");
    }
    let mut rgba = [0., 0., 0., 1.];
    if let Some(b) = background {
        if b.len() != 4 || b[3] != 1. || b[..3].iter().any(|v| !v.is_finite()) {
            return err("opaque finish background must contain finite RGB and exactly opaque A");
        }
        // Input A,AB,AG,AR,B,G,R. Output straight opaque RGBA.
        for j in 0..3 {
            let p = source[6 - j];
            let alpha = source[3 - j];
            let target = b[j];
            rgba[j] = if alpha == 1. {
                p
            } else if alpha == 0. && p == 0. {
                target
            } else {
                let v = f64::from(p) + (1. - f64::from(alpha)) * f64::from(target);
                let out = v as f32;
                if !v.is_finite() || !out.is_finite() {
                    return err("finished chromatic picture exceeds finite FLOAT32 range");
                }
                out
            };
        }
    } else {
        if source[..4].iter().any(|v| *v != 1.) {
            return err("chromatic transport is not fully opaque in A/AR/AG/AB; supply an explicit reviewed opaque background");
        }
        // No radiance arithmetic, no reinterpretation of unequal alphas,
        // and preserve every original RGB word, including signed zero.
        rgba[..3].copy_from_slice(&[source[6], source[5], source[4]]);
    }
    Ok(rgba)
}
fn frame(
    job: &Job,
    spec: SequencePackageSpec,
    output: &Path,
    scratch: &Path,
    pins: &mut Pins,
    budget: &mut u64,
    registration: &mut Option<Layout>,
) -> Res<(String, Value)> {
    crate::guard::check();
    crate::resource_limits::reserve(6 << 20)?;
    let path = canonical(&job.source_path, &job.sha256)?;
    let mut source = Input::open(
        path.clone(),
        job.sha256.clone(),
        crate::resource_limits::current().max_pixels,
    )?;
    *budget = budget
        .checked_sub(source.stamp.len())
        .ok_or("reviewed finish aggregate input bytes exceed 4 GiB")?;
    let layout = source.layout.clone();
    explicit_layout(&layout, spec)?;
    if let Some(first) = registration.as_ref() {
        if &layout != first {
            return err(
                "chromatic sequence source registration or color metadata differs across frames",
            );
        }
    } else {
        *registration = Some(layout.clone());
    }
    let picture = job
        .opaque_background
        .as_ref()
        .map(|p| background(p, job.frame, spec, &layout, scratch, pins, budget))
        .transpose()?;
    let scratch_memory = layout
        .w
        .checked_mul(28 + 16 + 16 + 4)
        .ok_or("chromatic finish row memory overflow")?;
    crate::resource_limits::reserve(
        (6usize << 20)
            .checked_add(scratch_memory)
            .ok_or("chromatic finish memory overflow")?,
    )?;
    let mut attrs = layout.meta.clone();
    // Ordinary straight A=1. Do not retain the component-associated marker
    // now that actual opacity was established; no source file is modified.
    attrs.insert(
        ALPHA_TAG.to_vec(),
        (b"string".to_vec(), b"straight".to_vec()),
    );
    let fields: Vec<_> = BEAUTY
        .iter()
        .map(|n| FlatAovChannel {
            name: n.to_string(),
            p_linear: *n == "A",
        })
        .collect();
    let mut writer = FlatAovWriter::create(
        output.to_str().ok_or("invalid finishing stage path")?,
        &layout,
        &fields,
        attrs,
    )?;
    let mut row = Vec::new();
    let mut planes: Vec<Vec<f32>> = (0..4).map(|_| Vec::with_capacity(layout.w)).collect();
    let mut raw = Vec::with_capacity(layout.w * 16);
    let mut hash = Sha256::new();
    for y in 0..layout.h {
        crate::guard::check();
        source.row(y, &mut row)?;
        for p in &mut planes {
            p.clear();
        }
        raw.clear();
        for x in 0..layout.w {
            if x % 256 == 0 {
                crate::guard::check();
            }
            let original = std::array::from_fn(|j| {
                let i = (j * layout.w + x) * 4;
                f32::from_le_bytes(row[i..i + 4].try_into().unwrap())
            });
            let b = picture.as_ref().map(|f| {
                let i = (y * layout.w + x) * 4;
                &f.d[i..i + 4]
            });
            let out = finish_pixel(original, b)
                .map_err(|e| format!("frame {} pixel ({x},{y}): {e}", job.frame))?;
            for v in out {
                raw.extend_from_slice(&v.to_le_bytes());
            }
            // Flat AOV writer's lexicographic channel planes A,B,G,R.
            for (plane, v) in planes.iter_mut().zip([out[3], out[2], out[1], out[0]]) {
                plane.push(v);
            }
        }
        hash.update(&raw);
        writer.row(&planes)?;
    }
    let stamp = source.stamp.clone();
    source.finish()?;
    remember(pins, &job.source_path, &path, &job.sha256, stamp.clone())?;
    writer.finish()?;
    Ok((
        hash.finish_hex(),
        json!({
            "frame":job.frame,"source_path":job.source_path,"source_sha256":job.sha256,"source_bytes":stamp.len(),
            "opaque_background":job.opaque_background.as_ref().map(|p|json!({"path":p.path,"sha256":p.sha256})),
            "mode":if picture.is_some(){"component_opacity_over_reviewed_opaque_picture"}else{"all_four_original_opacities_exactly_one"}
        }),
    ))
}
pub(super) fn run(a: &Value) -> Result<Value, String> {
    inner(a).map_err(|e| format!("finish chromatic sequence: {e}"))
}
fn inner(a: &Value) -> Res<Value> {
    let r: Request = serde_json::from_value(a.clone())?;
    let spec = SequencePackageSpec {
        width: r.width,
        height: r.height,
        first_frame: r.first_frame,
        rate_num: r.rate.num,
        rate_den: r.rate.den,
        gamut: r.gamut,
        reference_white_nits: r.reference_white_nits,
        frame_count: r.frames.len(),
    };
    spec.validate()?;
    let mut visits = 0u64;
    let pixels = u64::from(r.width) * u64::from(r.height);
    for (i, job) in r.frames.iter().enumerate() {
        if job.frame != r.first_frame + i as i64 {
            return err(
                "chromatic source rows require exact contiguous frame numbering in declared order",
            );
        }
        // Validate filenames/hash syntax before starting the package. Each
        // actual consumed path and stamp is rechecked in the frame producer.
        canonical(&job.source_path, &job.sha256)?;
        if let Some(b) = &job.opaque_background {
            canonical(&b.path, &b.sha256)?;
        }
        visits = visits
            .checked_add(pixels * (1 + u64::from(job.opaque_background.is_some())))
            .filter(|n| *n <= MAX_PIXEL_VISITS.min(crate::resource_limits::current().max_samples))
            .ok_or("chromatic sequence total source/background visits exceed session limit")?;
    }
    let mut package = OutputSequence::new(&r.output_dir, spec)?;
    let scratch = package.stage().join("reviewed-background.exr");
    let mut registration = None;
    let mut pins = Pins::new();
    let mut budget = MAX_INPUT_BYTES;
    let mut rows = Vec::with_capacity(r.frames.len());
    for job in &r.frames {
        let path = package.frame_path(job.frame)?;
        let (word_sha, mut provenance) = frame(
            job,
            spec,
            &path,
            &scratch,
            &mut pins,
            &mut budget,
            &mut registration,
        )?;
        let receipt = package.record_frame(job.frame, Some(&word_sha))?;
        provenance["output"] = serde_json::to_value(&receipt)?;
        rows.push(provenance);
    }
    if scratch.symlink_metadata().is_ok() {
        return err("unexpected finishing scratch remained before publication");
    }
    let receipt = package.finish_checked(
        json!({
            "profile":"verified_chromatic_opaque_finish_v1",
            "source_profile":String::from_utf8_lossy(PROFILE),
            "output_profile":"ordinary_scene_linear_straight_FLOAT32_RGBA_A1",
            "color_transform_applied":false,"resampling":false,
            "source_consumed_bytes_and_final_full_sha_verified":true,
            "input_bytes":MAX_INPUT_BYTES-budget,"decoded_source_pixel_visits":visits,
            "rate":{"num":r.rate.num,"den":r.rate.den},"first_frame":r.first_frame,
            "frames":rows,
        }),
        || final_verify(&pins).map_err(|e| e.to_string()),
    )?;
    Ok(
        json!({"package":receipt,"mode":"verified_chromatic_opaque_finish",
        "ordinary_scene_linear_sequence":true,"alpha_mode":"straight","opaque_alpha":1,
        "color_transform_applied":false,"source_consumed_bytes_and_final_full_sha_verified":true,
        "input_bytes":MAX_INPUT_BYTES-budget,"decoded_source_pixel_visits":visits}),
    )
}
