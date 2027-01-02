//! Certified reversible static Brown-Conrady STMap turnover bundle. No
//! legacy lens/effect arithmetic is changed and no inverse image-resampling
//! identity is promised. The pair is reviewed and hashed as raw data.
use super::*;
use crate::ext::verified_project_package as publish;
use exr::prelude::*;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    result::Result,
    sync::atomic::{AtomicU64, Ordering},
};
#[path = "verified_lens/kernel.rs"]
pub(crate) mod kernel;
#[path = "verified_lens/survey_pose.rs"]
mod survey_pose;
pub(super) fn survey_command() -> Command { survey_pose::command() }
use kernel::{Certificate, Direction, Grid, Lens, Stats};
const FORMAT: &str = "kimo_verified_brown_conrady_stmap_pair_v1";
const CONVENTION:&str="R=S=source_x/width, G=T=1-source_y/height, B=0, A=binary full-pixel-center support validity; FLOAT32 raw coordinates, top-origin output raster, bottom-origin T; no color or alpha association";
const MANIFEST_CAP: usize = 65536;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LensData {
    focal_px: f64,
    cx_px: f64,
    cy_px: f64,
    k1: f64,
    k2: f64,
    p1: f64,
    p2: f64,
}
impl LensData {
    fn lens(self) -> Lens {
        Lens {
            focal: self.focal_px,
            cx: self.cx_px,
            cy: self.cy_px,
            k1: self.k1,
            k2: self.k2,
            p1: self.p1,
            p2: self.p2,
        }
    }
    fn from_saved(k: sfm::Intr) -> Self {
        Self {
            focal_px: k.f,
            cx_px: k.cx,
            cy_px: k.cy,
            k1: k.k1,
            k2: k.k2,
            p1: k.p1,
            p2: k.p2,
        }
    }
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    clip_id: String,
    effect_id: String,
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Provenance {
    Explicit,
    SavedCalibration {
        clip_id: String,
        effect_id: String,
        source_sha256_at_attachment: Option<String>,
    },
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    width: usize,
    height: usize,
    certified_radius: f64,
    max_roundtrip_px: f64,
    dest_dir: String,
    lens: Option<LensData>,
    saved_calibration: Option<Saved>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifyRequest {
    directory: String,
    expect_manifest_sha256: String,
}
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CertificateRecord {
    min_jacobian_eigenvalue: f64,
    outer_boundary_margin_px: f64,
    canvas_corner_radius: f64,
}
impl From<Certificate> for CertificateRecord {
    fn from(c: Certificate) -> Self {
        Self {
            min_jacobian_eigenvalue: c.min_eigenvalue,
            outer_boundary_margin_px: c.min_outward_margin_px,
            canvas_corner_radius: c.corner_radius,
        }
    }
}
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Measure {
    valid_pixels: usize,
    invalid_pixels: usize,
    max_st_quantization_px: f64,
    max_inverse_error_bound_px: f64,
    max_encoded_roundtrip_bound_px: f64,
}
impl From<Stats> for Measure {
    fn from(s: Stats) -> Self {
        Self {
            valid_pixels: s.valid,
            invalid_pixels: s.invalid,
            max_st_quantization_px: s.max_st_quantization_px,
            max_inverse_error_bound_px: s.max_inverse_error_bound_px,
            max_encoded_roundtrip_bound_px: s.max_encoded_roundtrip_bound_px,
        }
    }
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MapRecord {
    file: String,
    bytes: u64,
    sha256: String,
    measure: Measure,
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    convention: String,
    width: usize,
    height: usize,
    lens: LensData,
    certified_radius: f64,
    max_roundtrip_px: f64,
    certificate: CertificateRecord,
    provenance: Provenance,
    undistort: MapRecord,
    redistort: MapRecord,
}
fn same(a: f64, b: f64) -> bool {
    a.is_finite() && b.is_finite() && (a - b).abs() <= 1e-10 * a.abs().max(b.abs()).max(1.)
}
fn measure_match(a: Measure, b: Measure) -> bool {
    a.valid_pixels == b.valid_pixels
        && a.invalid_pixels == b.invalid_pixels
        && same(a.max_st_quantization_px, b.max_st_quantization_px)
        && same(a.max_inverse_error_bound_px, b.max_inverse_error_bound_px)
        && same(
            a.max_encoded_roundtrip_bound_px,
            b.max_encoded_roundtrip_bound_px,
        )
}
fn sha_ok(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn validate_raster(w: usize, h: usize, limit: f64) -> Result<usize, String> {
    let n = w
        .checked_mul(h)
        .filter(|n| {
            *n > 0
                && *n <= kernel::MAX_PIXELS
                && *n as u64 <= crate::resource_limits::current().max_pixels
        })
        .ok_or("verified lens pair exceeds session or 8388608-pixel cap")?;
    if w > 16384 || h > 16384 || !(0.0001..=0.1).contains(&limit) {
        return Err("verified lens pair raster or max_roundtrip_px outside bounded profile".into());
    }
    // Concurrent raw writer/reader + coordinate grid. Check runtime limits
    // and explicitly keep only one map in memory at a time.
    crate::resource_limits::reserve(
        n.checked_mul(40)
            .and_then(|b| b.checked_add(8 << 20))
            .ok_or("verified lens pair allocation overflow")?,
    )?;
    Ok(n)
}
fn lens_input(ss: &Session, r: &Request) -> Result<(LensData, Provenance), String> {
    match (&r.lens, &r.saved_calibration) {
        (Some(l), None) => Ok((*l, Provenance::Explicit)),
        (None, Some(s)) => {
            if s.clip_id.is_empty() || s.effect_id.is_empty() {
                return Err("explicit calibrated clip and effect IDs required".into());
            }
            let clip = ss
                .project
                .find_clip(&s.clip_id)
                .ok_or("verified lens calibrated clip not found")?;
            let e = clip
                .effects
                .iter()
                .find(|e| e.id == s.effect_id)
                .ok_or("verified lens calibrated effect not found")?;
            if !matches!(e.kind.as_str(), "lens_undistort" | "lens_redistort")
                || calibration_size("verified lens pair", &e.params)?.is_none()
            {
                return Err("verified lens pair requires a persistent calibrated lens effect, not a session-dependent lens".into());
            }
            if e.params
                .values()
                .any(|p| !p.keys.is_empty() || !p.expr.is_empty())
                || e.strings.keys().any(|n| n != CAL_SHA)
                || ss.project.links.iter().any(|l| {
                    l.clip_id == s.clip_id && l.effect_id.as_deref() == Some(s.effect_id.as_str())
                })
                || ss.project.expr_scripts.iter().any(|l| {
                    l.clip_id == s.clip_id && l.effect_id.as_deref() == Some(s.effect_id.as_str())
                })
            {
                return Err("verified lens pair requires static saved calibration without drivers or color/effect wrappers".into());
            }
            let k = calibrated_lens(
                "verified lens pair",
                &e.params,
                &e.strings,
                r.width,
                r.height,
                0.,
            )?
            .ok_or("missing persistent lens parameters")?;
            Ok((
                LensData::from_saved(k),
                Provenance::SavedCalibration {
                    clip_id: s.clip_id.clone(),
                    effect_id: s.effect_id.clone(),
                    source_sha256_at_attachment: e
                        .strings
                        .get(CAL_SHA)
                        .map(|v| v.to_ascii_lowercase()),
                },
            ))
        }
        _ => Err("select exactly one explicit lens or static saved_calibration".into()),
    }
}
struct Stage {
    dir: PathBuf,
    published: bool,
}
impl Stage {
    fn new(parent: &Path) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..64 {
            let dir = parent.join(format!(
                ".kimo-verified-lens-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut b = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                b.mode(0o700);
            }
            match b.create(&dir) {
                Ok(()) => {
                    return Ok(Self {
                        dir,
                        published: false,
                    })
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("verified lens pair could not reserve fresh staging directory".into())
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}
fn byte_cap(n: usize) -> u64 {
    (n as u64) * 32 + (8 << 20)
}
fn regular(path: &Path, max: u64) -> Result<u64, String> {
    let m = fs::symlink_metadata(path)
        .map_err(|e| format!("verified lens file {}: {e}", path.display()))?;
    if !m.file_type().is_file() || m.len() == 0 || m.len() > max {
        return Err(
            "verified lens pair requires bounded regular non-symlink original files".into(),
        );
    }
    Ok(m.len())
}
fn write_map(path: &Path, w: usize, h: usize, grid: &Grid) -> Result<(), String> {
    let mut attributes = LayerAttributes::named("STMap");
    attributes.comments=Some("Kimo verified lens raw coordinates: R=S, G=T, B=0, A=explicit binary validity; see hashed bundle manifest.".into());
    let layer = Layer::new(
        (w, h),
        attributes,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|p: Vec2<usize>| {
            if p.x() % 256 == 0 && p.y() % 16 == 0 {
                crate::guard::check();
            }
            let [s, t, a] = grid.samples[p.y() * w + p.x()];
            (s, t, 0f32, a)
        }),
    );
    Image::from_layer(layer)
        .write()
        .non_parallel()
        .on_progress(|_| crate::guard::check())
        .to_file(path)
        .map_err(|e| format!("verified lens map write: {e}"))?;
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|f| f.sync_all())
        .map_err(|e| format!("verified lens map sync: {e}"))
}
fn check_header(path: &Path, w: usize, h: usize) -> Result<(), String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let m = exr::meta::MetaData::read_from_unbuffered(file.take(1 << 20), true)
        .map_err(|e| format!("verified lens EXR header: {e}"))?;
    let p = m
        .headers
        .first()
        .filter(|_| m.headers.len() == 1)
        .ok_or("verified lens map needs exactly one flat EXR part")?;
    if p.deep
        || p.data_window() != p.shared_attributes.display_window
        || p.data_window().position != Vec2(0, 0)
        || p.layer_size != Vec2(w, h)
        || p.shared_attributes.pixel_aspect != 1.
        || p.channels.list.len() != 4
        || p.channels
            .list
            .iter()
            .any(|x| x.sample_type != SampleType::F32 || x.sampling != Vec2(1, 1))
        || ["R", "G", "B", "A"]
            .iter()
            .any(|name| p.channels.list.iter().filter(|c| c.name.eq(*name)).count() != 1)
    {
        return Err("verified lens map must be exactly full zero-origin square-pixel FLOAT32 RGBA with no subsampling or missing channels".into());
    }
    Ok(())
}
fn verify_samples(path: &Path, w: usize, h: usize, grid: &Grid) -> Result<(), String> {
    check_header(path, w, h)?;
    // Use the actual production raw STMap reader, including all its data
    // domain and metadata/profile guards, not an ordinary image import.
    let (rw, rh, px) = crate::color::exr_channels::load_verified_lens_st_map(path, (w, h))?;
    if (rw, rh) != (w, h) || px.len() != grid.samples.len() {
        return Err("verified lens raw decoder registration mismatch".into());
    }
    for (i, (actual, want)) in px.iter().zip(&grid.samples).enumerate() {
        if i % 4096 == 0 {
            crate::guard::check();
        }
        if actual[0].to_bits() != want[0].to_bits()
            || actual[1].to_bits() != want[1].to_bits()
            || actual[2].to_bits() != 0f32.to_bits()
            || actual[3].to_bits() != want[2].to_bits()
        {
            return Err(format!(
                "verified lens map raw ST/blue/validity word mismatch at ({},{})",
                i % w,
                i / w
            ));
        }
    }
    Ok(())
}
fn emit(
    dir: &Path,
    l: Lens,
    c: Certificate,
    w: usize,
    h: usize,
    limit: f64,
    d: Direction,
    name: &str,
) -> Result<MapRecord, String> {
    let grid = kernel::generate(l, c, w, h, d, limit)?;
    let path = dir.join(name);
    write_map(&path, w, h, &grid)?;
    let bytes = regular(&path, byte_cap(grid.samples.len()))?;
    let fingerprint = crate::proxy::fingerprint(&path)?;
    verify_samples(&path, w, h, &grid)?;
    if crate::proxy::fingerprint(&path)?.sha256 != fingerprint.sha256 {
        return Err("verified lens stage changed during raw reopen".into());
    }
    Ok(MapRecord {
        file: name.into(),
        bytes,
        sha256: fingerprint.sha256,
        measure: grid.stats.into(),
    })
}
fn inspect_map(
    dir: &Path,
    l: Lens,
    c: Certificate,
    w: usize,
    h: usize,
    limit: f64,
    d: Direction,
    r: &MapRecord,
    name: &str,
) -> Result<(), String> {
    if r.file != name || !sha_ok(&r.sha256) {
        return Err("verified lens manifest map role/path or SHA256 is not canonical".into());
    }
    let p = dir.join(name);
    if regular(&p, byte_cap(w * h))? != r.bytes || crate::proxy::fingerprint(&p)?.sha256 != r.sha256
    {
        return Err(format!(
            "verified lens {name} original bytes differ from the reviewed manifest"
        ));
    }
    let grid = kernel::generate(l, c, w, h, d, limit)?;
    verify_samples(&p, w, h, &grid)?;
    if !measure_match(grid.stats.into(), r.measure) {
        return Err(
            "verified lens manifest measured coordinate bounds or validity count differ".into(),
        );
    }
    if crate::proxy::fingerprint(&p)?.sha256 != r.sha256 {
        return Err("verified lens map changed during exact revalidation".into());
    }
    Ok(())
}
fn write_manifest(path: &Path, m: &Manifest) -> Result<String, String> {
    let b = serde_json::to_vec_pretty(m).map_err(|e| e.to_string())?;
    if b.len() > MANIFEST_CAP {
        return Err("verified lens manifest byte limit exceeded".into());
    }
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    f.write_all(&b)
        .and_then(|_| f.sync_all())
        .map_err(|e| e.to_string())?;
    drop(f);
    Ok(crate::deps::sha256_hex(&b))
}
fn read_manifest(dir: &Path, expected: &str) -> Result<Manifest, String> {
    if !sha_ok(expected) {
        return Err("verified lens pair requires reviewed lowercase full manifest SHA256".into());
    }
    let p = dir.join("manifest.json");
    let n = regular(&p, MANIFEST_CAP as u64)?;
    let mut b = Vec::new();
    fs::File::open(&p)
        .map_err(|e| e.to_string())?
        .take(MANIFEST_CAP as u64 + 1)
        .read_to_end(&mut b)
        .map_err(|e| e.to_string())?;
    if b.len() as u64 != n || crate::deps::sha256_hex(&b) != expected {
        return Err("verified lens pair manifest SHA256 mismatch".into());
    }
    // Direct typed deserialization refuses duplicate struct fields and
    // unknown fields at every level; do not parse via Value first.
    let m: Manifest =
        serde_json::from_slice(&b).map_err(|e| format!("verified lens manifest: {e}"))?;
    if m.format != FORMAT || m.convention != CONVENTION {
        return Err("verified lens manifest format or coordinate/validity contract differs".into());
    }
    if let Provenance::SavedCalibration {
        clip_id,
        effect_id,
        source_sha256_at_attachment,
    } = &m.provenance
    {
        if clip_id.is_empty()
            || effect_id.is_empty()
            || source_sha256_at_attachment
                .as_ref()
                .is_some_and(|x| !sha_ok(x))
        {
            return Err(
                "verified lens manifest saved-calibration provenance is not canonical".into(),
            );
        }
    }
    Ok(m)
}
fn export(ss: &mut Session, a: &Value) -> Result<Value, String> {
    if !cfg!(any(target_os = "linux", windows)) {
        return Err("atomic verified lens pair publication supports Windows/Linux".into());
    }
    let r: Request = serde_json::from_value(a.clone())
        .map_err(|e| format!("verified lens pair request: {e}"))?;
    validate_raster(r.width, r.height, r.max_roundtrip_px)?;
    let (lens, provenance) = lens_input(ss, &r)?;
    let l = lens.lens();
    let c = kernel::certify(l, r.width, r.height, r.certified_radius)?;
    let dest = publish::destination(&r.dest_dir)?;
    let parent = dest
        .parent()
        .ok_or("verified lens destination parent missing")?;
    let mut stage = Stage::new(parent)?;
    let u = emit(
        &stage.dir,
        l,
        c,
        r.width,
        r.height,
        r.max_roundtrip_px,
        Direction::Undistort,
        "undistort.exr",
    )?;
    let d = emit(
        &stage.dir,
        l,
        c,
        r.width,
        r.height,
        r.max_roundtrip_px,
        Direction::Redistort,
        "redistort.exr",
    )?;
    let m = Manifest {
        format: FORMAT.into(),
        convention: CONVENTION.into(),
        width: r.width,
        height: r.height,
        lens,
        certified_radius: r.certified_radius,
        max_roundtrip_px: r.max_roundtrip_px,
        certificate: c.into(),
        provenance,
        undistort: u,
        redistort: d,
    };
    let manifest_path = stage.dir.join("manifest.json");
    let hash = write_manifest(&manifest_path, &m)?;
    let mut reply = json!({"directory":dest,"manifest":dest.join("manifest.json"),"manifest_sha256":hash,"verified_pair":m,"source_reverified":false,"output_transform_applied":false});
    crate::guard::check();
    publish::sync_dir(&stage.dir)?;
    crate::guard::check();
    publish::publish(&stage.dir, &dest)?;
    stage.published = true;
    reply["parent_directory_synced"] = json!(cfg!(unix) && publish::sync_dir(parent).is_ok());
    Ok(reply)
}
fn verify(_: &mut Session, a: &Value) -> Result<Value, String> {
    let r: VerifyRequest =
        serde_json::from_value(a.clone()).map_err(|e| format!("verify lens pair request: {e}"))?;
    let dir = PathBuf::from(&r.directory)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !dir.is_dir() {
        return Err("verified lens pair requires existing bundle directory".into());
    }
    let m = read_manifest(&dir, &r.expect_manifest_sha256)?;
    validate_raster(m.width, m.height, m.max_roundtrip_px)?;
    let l = m.lens.lens();
    let c = kernel::certify(l, m.width, m.height, m.certified_radius)?;
    let cr: CertificateRecord = c.into();
    if !same(
        cr.min_jacobian_eigenvalue,
        m.certificate.min_jacobian_eigenvalue,
    ) || !same(
        cr.outer_boundary_margin_px,
        m.certificate.outer_boundary_margin_px,
    ) || !same(cr.canvas_corner_radius, m.certificate.canvas_corner_radius)
    {
        return Err(
            "verified lens manifest continuous certificate differs from recalibration".into(),
        );
    }
    inspect_map(
        &dir,
        l,
        c,
        m.width,
        m.height,
        m.max_roundtrip_px,
        Direction::Undistort,
        &m.undistort,
        "undistort.exr",
    )?;
    inspect_map(
        &dir,
        l,
        c,
        m.width,
        m.height,
        m.max_roundtrip_px,
        Direction::Redistort,
        &m.redistort,
        "redistort.exr",
    )?;
    // Recheck the first map as well after the second map's full decode.
    // These are uncached identities, not an OS lock against further edits.
    for record in [&m.undistort, &m.redistort] {
        let p = dir.join(&record.file);
        if regular(&p, byte_cap(m.width * m.height))? != record.bytes
            || crate::proxy::fingerprint(&p)?.sha256 != record.sha256
        {
            return Err("verified lens map changed before pair validation completed".into());
        }
    }
    read_manifest(&dir, &r.expect_manifest_sha256)?;
    Ok(
        json!({"directory":dir,"manifest_sha256":r.expect_manifest_sha256,"verified_pair":m,"exact_raw_st_words":true,"source_reverified":false,"output_transform_applied":false}),
    )
}
pub(super) fn commands() -> [Command; 2] {
    let mut schema=obj(vec![
        ("width",json!({"type":"integer","minimum":1,"maximum":16384})),("height",json!({"type":"integer","minimum":1,"maximum":16384})),
        ("certified_radius",n("explicit genuinely calibrated convex disk radius in normalized focal coordinates .01..8")),
        ("max_roundtrip_px",n("maximum encoded coordinate inverse roundtrip bound .0001..0.1 pixels")),
        ("dest_dir",s("explicit absolute new bundle directory; existing parent; no overwrite")),
        ("lens",json!({"type":"object","additionalProperties":false,"required":["focal_px","cx_px","cy_px","k1","k2","p1","p2"],"properties":{"focal_px":{"type":"number"},"cx_px":{"type":"number"},"cy_px":{"type":"number"},"k1":{"type":"number"},"k2":{"type":"number"},"p1":{"type":"number"},"p2":{"type":"number"}}})),
        ("saved_calibration",json!({"type":"object","additionalProperties":false,"required":["clip_id","effect_id"],"properties":{"clip_id":{"type":"string"},"effect_id":{"type":"string"}}}))
    ],&["width","height","certified_radius","max_roundtrip_px","dest_dir"]);
    schema["additionalProperties"] = json!(false);
    let mut v = obj(
        vec![
            ("directory", s("reviewed verified lens pair directory")),
            (
                "expect_manifest_sha256",
                s("full manifest hash returned by export; lowercase"),
            ),
        ],
        &["directory", "expect_manifest_sha256"],
    );
    v["additionalProperties"] = json!(false);
    [
        Command{name:"export_verified_lens_stmap_pair",description:"Export an atomic, mathematically certified Brown-Conrady inverse lens map pair. Explicit calibrated grid and lens or static saved calibration, plus reviewed disk radius and maximum coordinate roundtrip error. Strict positive Jacobian bound over convex disk and inverse existence on the full canvas; safeguarded residual-bounded inverse. Actual raw FLOAT32 EXR S/T with full-pixel-center support validity A, no clamping or color transform. Exact native reopen and hashed manifest; new directory only on Windows/Linux. Pair certifies coordinates, not physical calibration or lossless image resampling.",mutates:false,schema,run:export},
        Command{name:"verify_lens_stmap_pair",description:"Revalidate a reviewed native lens map pair against its exact manifest SHA256. Strict fixed names, original file hashes, registered raw EXR dimensions/metadata, recomputed continuous inverse certificate and all raw ST/validity words. No project changes or calibration-source remeasurement.",mutates:false,schema:v,run:verify}
    ]
}
