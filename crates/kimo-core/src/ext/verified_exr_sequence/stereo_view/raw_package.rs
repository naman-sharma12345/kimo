//! Explicit raw stereo-view coverage utility package transaction (NOT ordinary
//! verified scene-linear picture manifest). Named numerical channels,
//! exact native read-back and full file recheck before atomic publish.
use crate::{
    deps::Sha256,
    ext::{
        verified_exr_sequence::{
            input_plate::{bounded_fingerprint, path_stamp},
            output_package::SequencePackageReceipt,
        },
        verified_project_package as publish,
    },
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
const MAX_RAW_FILE: u64 = 256 << 20;
const MAX_MANIFEST: usize = 2 << 20;
const MAX_PROVENANCE: usize = 16 << 20;
static NEXT: AtomicU64 = AtomicU64::new(0);
fn missing(p: &Path) -> Result<(), String> {
    match fs::symlink_metadata(p) {
        Ok(_) => {
            Err("stereo view verified raw/view destination or staged member already exists".into())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}
fn plain_member(path: &Path, directory: bool) -> Result<bool, String> {
    let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if m.file_type().is_symlink() {
        return Ok(false);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Ok(false);
        }
    }
    Ok(if directory { m.is_dir() } else { m.is_file() })
}
pub(super) struct Stage {
    path: PathBuf,
    destination: PathBuf,
    published: bool,
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
impl Stage {
    pub(super) fn new(dest: &Path) -> Result<Self, String> {
        if !cfg!(any(target_os = "linux", windows)) {
            return Err(
                "stereo view atomic no-replace raw/view publication requires Linux or Windows"
                    .into(),
            );
        }
        if !dest.is_absolute() || dest.to_str().is_none_or(|s| s.len() > 4096) {
            return Err("stereo view explicit bounded absolute absent destination required".into());
        }
        let parent = dest
            .parent()
            .ok_or("stereo view destination parent missing")?;
        if !plain_member(parent, true)? {
            return Err("stereo view destination parent must be a real directory".into());
        }
        let parent = parent.canonicalize().map_err(|e| e.to_string())?;
        let destination = parent.join(
            dest.file_name()
                .ok_or("stereo view destination name missing")?,
        );
        missing(&destination)?;
        for _ in 0..64 {
            let p = parent.join(format!(
                ".kimo-stereo-view-utility-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&p) {
                Ok(()) => {
                    return Ok(Self {
                        path: p,
                        destination,
                        published: false,
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("stereo view private stage creation: {e}")),
            }
        }
        Err("stereo view unable to allocate private stage".into())
    }
    pub(super) fn path(&self) -> &Path {
        &self.path
    }
    pub(super) fn destination(&self) -> &Path {
        &self.destination
    }
    fn verify_members(&self, records: &[Record]) -> Result<(), String> {
        if !plain_member(&self.path, true)? {
            return Err("stereo view private stage is no longer a plain directory".into());
        }
        let mut names: BTreeSet<_> = records.iter().map(|r| r.file.as_str()).collect();
        names.extend(["manifest.json", "provenance.json", "view"]);
        for e in fs::read_dir(&self.path).map_err(|e| e.to_string())? {
            crate::guard::check();
            let e = e.map_err(|e| e.to_string())?;
            let name = e.file_name();
            let name = name
                .to_str()
                .ok_or("stereo view unexpected non-UTF8 staged member")?;
            if !names.remove(name) {
                return Err("stereo view unexpected staged member/private scratch".into());
            }
            if !plain_member(&e.path(), name == "view")? {
                return Err("stereo view unexpected staged file type".into());
            }
        }
        if !names.is_empty() {
            return Err("stereo view staged raw/view package is incomplete".into());
        }
        Ok(())
    }
    pub(super) fn finish(
        mut self,
        records: &[Record],
        manifest: &str,
        provenance: &str,
        view: &SequencePackageReceipt,
        check_originals: impl FnOnce() -> Result<(), String>,
    ) -> Result<bool, String> {
        if view.directory != self.path.join("view") {
            return Err("stereo view staged view receipt path differs from private child".into());
        }
        publish::sync_dir(&self.path)?;
        // The potentially slow live original checks happen FIRST. All
        // staged output identities and both exact member sets are then
        // checked as the last gates before the single outer publication.
        // Never leave a long rehash of originals after output checks.
        check_originals()?;
        self.verify_members(records)?;
        verify_child_names(view)?;
        let mut checked = Vec::<CheckedOutput>::new();
        for r in &view.frames {
            check_output(
                &mut checked,
                view.directory.join(&r.file),
                Some(r.bytes),
                MAX_RAW_FILE,
                &r.sha256,
                "stereo view staged view frame changed before outer publication",
            )?;
        }
        for (name, digest, cap, reason) in [
            (
                "manifest.json",
                &view.manifest_sha256,
                1u64 << 20,
                "stereo view staged view manifest changed before outer publication",
            ),
            (
                "provenance.json",
                &view.provenance_sha256,
                32u64 << 20,
                "stereo view staged view provenance changed before outer publication",
            ),
        ] {
            check_output(
                &mut checked,
                view.directory.join(name),
                None,
                cap,
                digest,
                reason,
            )?;
        }
        for r in records {
            check_output(
                &mut checked,
                self.path.join(&r.file),
                Some(r.bytes),
                MAX_RAW_FILE,
                &r.sha256,
                "stereo view actual staged raw utility bytes changed before publication",
            )?;
        }
        for (name, digest, cap) in [
            ("manifest.json", manifest, MAX_MANIFEST),
            ("provenance.json", provenance, MAX_PROVENANCE),
        ] {
            check_output(
                &mut checked,
                self.path.join(name),
                None,
                cap as u64,
                digest,
                "stereo view staged manifest/provenance hash changed",
            )?;
        }
        // File identities were fully hashed above. Recheck stamps and
        // exact directory membership/types again to detect ordinary
        // concurrent modifications/additions during output checkout.
        // Stage is private; no claim of a filesystem-wide lock against
        // a malicious same-UID process after the last check.
        for f in checked {
            crate::guard::check();
            if path_stamp(&f.path, f.cap)? != f.stamp {
                return Err(
                    "stereo view staged output changed during final publication checks".into(),
                );
            }
        }
        verify_child_names(view)?;
        self.verify_members(records)?;
        crate::guard::check();
        publish::publish(&self.path, &self.destination)?;
        self.published = true;
        Ok(self
            .destination
            .parent()
            .is_some_and(|p| publish::sync_dir(p).is_ok()))
    }
}
struct CheckedOutput {
    path: PathBuf,
    cap: u64,
    stamp: crate::proxy::Stamp,
}
fn check_output(
    checked: &mut Vec<CheckedOutput>,
    path: PathBuf,
    bytes: Option<u64>,
    cap: u64,
    digest: &str,
    reason: &str,
) -> Result<(), String> {
    let stamp = path_stamp(&path, cap).map_err(|e| format!("{reason}: {e}"))?;
    let f = bounded_fingerprint(&path, bytes.unwrap_or(stamp.bytes), cap, None)
        .map_err(|e| format!("{reason}: {e}"))?;
    if f.sha256 != digest {
        return Err(reason.into());
    }
    checked.push(CheckedOutput {
        path,
        cap,
        stamp: f.stamp,
    });
    Ok(())
}
fn verify_child_names(receipt: &SequencePackageReceipt) -> Result<(), String> {
    if !plain_member(&receipt.directory, true)? {
        return Err("stereo view staged child is no longer a plain directory".into());
    }
    let mut names: BTreeSet<_> = receipt.frames.iter().map(|r| r.file.as_str()).collect();
    names.extend(["manifest.json", "provenance.json"]);
    for entry in fs::read_dir(&receipt.directory).map_err(|e| e.to_string())? {
        crate::guard::check();
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        if !name.to_str().is_some_and(|n| names.remove(n)) || !plain_member(&entry.path(), false)? {
            return Err(
                "stereo view staged view contains an unexpected member or file type".into(),
            );
        }
    }
    if !names.is_empty() {
        return Err("stereo view staged view missing a reviewed member".into());
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct Record {
    pub frame: i64,
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
    pub interleaved_raw_f32le_sha256: String,
}

fn words(data: &[&[f32]], pixels: usize) -> String {
    let mut h = Sha256::new();
    let mut buf = Vec::with_capacity(1 << 16);
    for at in (0..pixels).step_by(1024) {
        crate::guard::check();
        buf.clear();
        for i in at..(at + 1024).min(pixels) {
            for c in data {
                buf.extend_from_slice(&c[i].to_le_bytes());
            }
        }
        h.update(&buf);
    }
    h.finish_hex()
}
fn write_raw(
    path: &Path,
    raw: Vec<Vec<f32>>,
    names: &[String],
    w: usize,
    h: usize,
    frame: i64,
    rate: (i64, i64),
) -> Result<(), String> {
    use exr::prelude::*;
    let mut attr = LayerAttributes::named("data-aov");
    attr.comments = Some(Text::from(
        "Reviewed conditional intermediate-camera ray coverage utility: KNOWN inclusive actual evidenced surface/empty; EMPTY reviewed no plane; UNKNOWN explicit unobserved nearer plane; SURFACE observed surface; COV_Dxxx per-disparity surface coverage. No scene-color transform, scalar depth or inferred hidden rays.",
    ));
    for (k, v) in [
        ("kimoPlateFrame", frame),
        ("kimoPlateRateNum", rate.0),
        ("kimoPlateRateDen", rate.1),
    ] {
        attr.other.insert(
            Text::from(k),
            AttributeValue::I32(i32::try_from(v).map_err(|e| e.to_string())?),
        );
    }
    let channels = AnyChannels::sort(
        names
            .iter()
            .zip(raw)
            .map(|(name, values)| {
                let mut ch = AnyChannel::new(name.as_str(), FlatSamples::F32(values));
                ch.quantize_linearly = true;
                ch
            })
            .collect(),
    );
    let layer = Layer::new((w, h), attr, Encoding::SMALL_FAST_LOSSLESS, channels);
    Image::from_layer(layer)
        .write()
        .non_parallel()
        .to_file(path)
        .map_err(|e| e.to_string())
}
fn verify_header(
    path: &Path,
    w: usize,
    h: usize,
    frame: i64,
    rate: (i64, i64),
    names: &[String],
) -> Result<(), String> {
    use exr::prelude::*;
    let meta = MetaData::read_from_unbuffered(
        File::open(path).map_err(|e| e.to_string())?.take(1 << 20),
        true,
    )
    .map_err(|e| format!("stereo view raw header reopen: {e}"))?;
    MetaData::validate(&meta.headers, true)
        .map_err(|e| format!("stereo view raw metadata: {e}"))?;
    if meta.headers.len() != 1 {
        return Err("stereo view raw utility must have one flat part".into());
    }
    let q = &meta.headers[0];
    if q.deep
        || q.layer_size != Vec2(w, h)
        || q.data_window() != q.shared_attributes.display_window
        || q.data_window().position != Vec2(0, 0)
        || q.shared_attributes.pixel_aspect != 1.
        || q.shared_attributes.chromaticities.is_some()
        || q.own_attributes.white_luminance.is_some()
        || !q
            .own_attributes
            .layer_name
            .as_ref()
            .is_some_and(|x| x.eq("data-aov"))
        || !matches!(
            q.compression,
            Compression::Uncompressed
                | Compression::RLE
                | Compression::ZIP1
                | Compression::ZIP16
                | Compression::PIZ
        )
    {
        return Err(
            "stereo view raw EXR unambiguous flat non-color raster/encoding mismatch".into(),
        );
    }
    if let exr::meta::BlockDescription::Tiles(t) = q.blocks {
        if t.level_mode != exr::meta::attribute::LevelMode::Singular {
            return Err("stereo view raw utility must be single resolution".into());
        }
    }
    if q.channels.list.len() != names.len()
        || names.iter().any(|n| {
            q.channels
                .list
                .iter()
                .filter(|c| {
                    c.name.eq(n.as_str())
                        && c.sample_type == SampleType::F32
                        && c.sampling == Vec2(1, 1)
                        && c.quantize_linearly
                })
                .count()
                != 1
        })
    {
        return Err(
            "stereo view raw EXR exact named FLOAT32 data coverage channels mismatch".into(),
        );
    }
    for (k, v) in [
        ("kimoPlateFrame", frame),
        ("kimoPlateRateNum", rate.0),
        ("kimoPlateRateDen", rate.1),
    ] {
        if !q
            .own_attributes
            .other
            .iter()
            .any(|(key, x)| key.eq(k) && matches!(x,AttributeValue::I32(n) if i64::from(*n)==v))
        {
            return Err("stereo view raw utility frame/clock metadata mismatch".into());
        }
    }
    Ok(())
}

pub(super) fn record(
    stage: &Stage,
    data: Vec<Vec<f32>>,
    names: &[String],
    w: usize,
    h: usize,
    frame: i64,
    rate: (i64, i64),
) -> Result<Record, String> {
    use exr::prelude::{ReadChannels as _, ReadImage as _, ReadLayers as _};
    let file = format!("frame_{frame:08}.exr");
    let path = stage.path.join(&file);
    missing(&path)?;
    let pixels = w
        .checked_mul(h)
        .ok_or("stereo view raw producer raster overflow")?;
    if names.len() != data.len()
        || !(6..=12).contains(&names.len())
        || data.iter().any(|v| v.len() != pixels)
    {
        return Err("stereo view raw producer exact channel/raster extent mismatch".into());
    }
    for i in 0..pixels {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if data.iter().any(|v| !(0. ..=1.).contains(&v[i]))
            || (f64::from(data[0][i]) + f64::from(data[2][i]) - 1.).abs() > 1e-7
            || (f64::from(data[1][i]) + f64::from(data[3][i]) - f64::from(data[0][i])).abs() > 1e-7
            || (data[4..].iter().map(|v| f64::from(v[i])).sum::<f64>() - f64::from(data[3][i]))
                .abs()
                > 2e-7
        {
            return Err(
                "stereo view raw producer finite positive stored coverage closure differs".into(),
            );
        }
    }
    let expected = words(&data.iter().map(Vec::as_slice).collect::<Vec<_>>(), pixels);
    // Move exact producer planes into the writer, no duplicated raw
    // frame; the independent native reopen hash in canonical channel
    // order proves every produced FLOAT32 word survived the codec.
    write_raw(&path, data, names, w, h, frame, rate)?;
    OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    let st = path_stamp(&path, MAX_RAW_FILE)?;
    let before = bounded_fingerprint(&path, st.bytes, MAX_RAW_FILE, None)?;
    verify_header(&path, w, h, frame, rate, names)?;
    crate::resource_limits::reserve(
        pixels
            .checked_mul(4 * names.len())
            .ok_or("stereo view raw reopen allocation overflow")?,
    )?;
    let img = exr::prelude::read()
        .no_deep_data()
        .largest_resolution_level()
        .all_channels()
        .all_layers()
        .all_attributes()
        .non_parallel()
        .from_file(&path)
        .map_err(|e| format!("stereo view raw coverage native reopen: {e}"))?;
    if img.layer_data.len() != 1 {
        return Err("stereo view raw utility reopened wrong number of parts".into());
    }
    let layer = &img.layer_data[0];
    if layer.size != exr::math::Vec2(w, h) || layer.channel_data.list.len() != names.len() {
        return Err("stereo view raw utility reopened shape differs".into());
    }
    let mut decoded = Vec::with_capacity(names.len());
    for name in names {
        let p = layer
            .channel_data
            .list
            .iter()
            .find(|p| p.name.eq(name.as_str()))
            .ok_or("stereo view raw utility reopened missing channel")?;
        let exr::image::FlatSamples::F32(v) = &p.sample_data else {
            return Err("stereo view raw utility reopened non-FLOAT channel".into());
        };
        if v.len() != pixels {
            return Err("stereo view raw utility reopened word count mismatch".into());
        }
        decoded.push(v.as_slice());
    }
    if words(&decoded, pixels) != expected {
        return Err("stereo view raw utility actual native decoded FLOAT32 words differ".into());
    }
    drop(decoded);
    drop(img);
    let after = bounded_fingerprint(&path, st.bytes, MAX_RAW_FILE, None)?;
    if before.sha256 != after.sha256 || before.stamp != after.stamp {
        return Err("stereo view raw utility changed during native reopen".into());
    }
    Ok(Record {
        frame,
        file,
        bytes: st.bytes,
        sha256: after.sha256,
        interleaved_raw_f32le_sha256: expected,
    })
}
pub(super) fn write_json(stage: &Stage, name: &str, v: &Value) -> Result<String, String> {
    let cap = match name {
        "manifest.json" => MAX_MANIFEST,
        "provenance.json" => MAX_PROVENANCE,
        _ => return Err("stereo view unexpected raw manifest filename".into()),
    };
    let mut bytes = serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    if bytes.len() > cap {
        return Err("stereo view bounded manifest/provenance bytes exceeded".into());
    }
    let p = stage.path.join(name);
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&p)
        .map_err(|e| e.to_string())?;
    f.write_all(&bytes)
        .and_then(|_| f.sync_all())
        .map_err(|e| e.to_string())?;
    drop(f);
    let h = bounded_fingerprint(&p, bytes.len() as u64, cap as u64, None)?;
    if h.sha256 != crate::deps::sha256_hex(&bytes) {
        return Err("stereo view raw manifest/provenance byte reopen mismatch".into());
    }
    Ok(h.sha256)
}
