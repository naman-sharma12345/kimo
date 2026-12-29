//! Explicitly reviewed D65 relative-display-linear -> DCDM XYZ12 ->
//! native cinema2K/24 JPEG2000 SMPTE plaintext picture Track File.
//! Not an automatic scene ODT or whole DCP/DI certification.
use super::{kit::*, verified_project_package as package};
use crate::{
    deps::{sha256_hex, Sha256},
    effects::Frame,
    model::Project,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command as Process, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
const W: usize = 2048;
const H: usize = 1080;
const N: usize = W * H * 3 * 2;
const MAX_FRAME: usize = 1_302_083;
const MAX_COMPONENT: usize = 1_041_666;
const MAX_COUNT: u64 = 96;
const MAX_RECORD: u64 = 1_000_000;
const SDK: &str = "2.13.2";
const SCALE: f64 = 48. / 52.37;
const PROFILE: &str = "reviewed_d65_48nit_display_linear";
const MAX_TOOL: u64 = 64 << 20;
const OP_ATOM: &str = "060e2b34040101020d01020110000000";
const GENERIC: &str = "060e2b34040101030d010301027f0100";
const J2K_CONTAINER: &str = "060e2b34040101070d010301020c0100";
const COMPRESSION: &str = "060e2b34040101090401020203010103";
const HEADER: &str = "060e2b34020501010d01020101020400";
const BODY: &str = "060e2b34020501010d01020101030400";
const FOOTER: &str = "060e2b34020501010d01020101040400";
const PRIMER: &str = "060e2b34020501010d01020101050100";
const RGBA: &str = "060e2b34025301010d01010101012900";
const J2K_DESC: &str = "060e2b34025301010d01010101015a00";
const SOURCE: &str = "060e2b34025301010d01010101013700";
const ESSENCE: &str = "060e2b34010201010d01030115010801";
const INDEX: &str = "060e2b34025301010d01020101100100";
const RIP: &str = "060e2b34020501010d01020101110100";
const FILL: &str = "060e2b34010101020301021001000000";
const LAYOUT: [u8; 16] = [0xd8, 12, 0xd9, 12, 0xda, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const COD: [u8; 16] = [
    1, 4, 0, 1, 1, 5, 3, 3, 0, 0, 0x77, 0x88, 0x88, 0x88, 0x88, 0x88,
];
fn io(e: std::io::Error) -> String {
    e.to_string()
}
fn be16(b: &[u8]) -> u16 {
    u16::from_be_bytes(b[..2].try_into().unwrap())
}
fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes(b[..4].try_into().unwrap())
}
fn be64(b: &[u8]) -> u64 {
    u64::from_be_bytes(b[..8].try_into().unwrap())
}
fn ul(s: &str) -> [u8; 16] {
    std::array::from_fn(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
}
fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn valid_uuid(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && s.bytes().any(|b| b != b'0')
}
fn seek_name(dir: &Path, i: usize) -> PathBuf {
    dir.join(format!("frame_{i:06}.j2c"))
}
fn open_regular(path: &Path) -> Result<File, String> {
    let m = fs::symlink_metadata(path).map_err(io)?;
    if !m.is_file() || m.file_type().is_symlink() {
        return Err("cinema reviewed file must be regular nonsymlink".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("cinema reviewed file refuses reparse input".into());
        }
    }
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.custom_flags(0x00200000);
    }
    let f = o.open(path).map_err(io)?;
    if !f.metadata().map_err(io)?.is_file() {
        return Err("cinema source open handle not regular".into());
    }
    Ok(f)
}
#[derive(PartialEq, Eq)]
struct RegularStamp {
    bytes: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    #[cfg(windows)]
    creation: u64,
}
fn regular_stamp(m: &fs::Metadata) -> Result<RegularStamp, String> {
    if !m.is_file() || m.file_type().is_symlink() {
        return Err("cinema reviewed source must be regular nonsymlink file".into());
    }
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    #[cfg(windows)]
    use std::os::windows::fs::MetadataExt;
    #[cfg(windows)]
    if m.file_attributes() & 0x400 != 0 {
        return Err("cinema reviewed source refuses reparse input".into());
    }
    Ok(RegularStamp {
        bytes: m.len(),
        modified: m.modified().map_err(io)?,
        #[cfg(unix)]
        identity: (m.dev(), m.ino(), m.ctime(), m.ctime_nsec()),
        #[cfg(windows)]
        creation: m.creation_time(),
    })
}
fn snapshot(path: &Path, dest: Option<&Path>, sha: &str, max: u64) -> Result<u64, String> {
    if !digest(sha) {
        return Err("cinema input requires reviewed lowercase full SHA-256".into());
    }
    let st = regular_stamp(&fs::symlink_metadata(path).map_err(io)?)?;
    if st.bytes == 0 || st.bytes > max {
        return Err("cinema input native byte extent outside cap".into());
    }
    let mut f = open_regular(path)?;
    if regular_stamp(&f.metadata().map_err(io)?)? != st {
        return Err("cinema source identity changed during guarded open".into());
    }
    let mut out = dest
        .map(|p| {
            OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(p)
                .map_err(io)
        })
        .transpose()?;
    let mut hash = Sha256::new();
    let mut left = st.bytes;
    let mut b = [0u8; 65536];
    while left > 0 {
        crate::guard::check();
        let n = left.min(b.len() as u64) as usize;
        f.read_exact(&mut b[..n]).map_err(io)?;
        hash.update(&b[..n]);
        if let Some(w) = &mut out {
            w.write_all(&b[..n]).map_err(io)?
        }
        left -= n as u64;
    }
    if f.read(&mut [0]).map_err(io)? != 0
        || regular_stamp(&f.metadata().map_err(io)?)? != st
        || regular_stamp(&fs::symlink_metadata(path).map_err(io)?)? != st
        || hash.finish_hex() != sha
    {
        return Err("cinema source full content identity changed or mismatched".into());
    }
    if let Some(w) = out {
        w.sync_all().map_err(io)?
    }
    Ok(st.bytes)
}
fn small(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    let mut f = open_regular(path)?;
    let n = usize::try_from(f.metadata().map_err(io)?.len()).map_err(|_| "cinema size overflow")?;
    if n == 0 || n > max {
        return Err("cinema file extent exceeds bounded read".into());
    }
    crate::resource_limits::reserve(n)?;
    let mut b = vec![0; n];
    f.read_exact(&mut b).map_err(io)?;
    if f.read(&mut [0]).map_err(io)? != 0 {
        return Err("cinema file grew during read".into());
    }
    Ok(b)
}
fn write(path: &Path, b: &[u8]) -> Result<(), String> {
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(io)?;
    f.write_all(b).map_err(io)?;
    f.sync_all().map_err(io)
}
struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn stage(dest: &Path) -> Result<Stage, String> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = dest
        .parent()
        .ok_or("cinema destination parent missing")?
        .join(format!(
            ".kimo-cinema-picture-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&dir).map_err(io)?
    }
    #[cfg(not(unix))]
    fs::create_dir(&dir).map_err(io)?;
    Ok(Stage(dir))
}
#[derive(Clone)]
struct Trusted {
    original: PathBuf,
    private: PathBuf,
    sha: String,
    bytes: u64,
}
impl Trusted {
    fn install(stage: &Path, env: &str, name: &str) -> Result<Self, String> {
        let original = std::env::var_os(env)
            .map(PathBuf::from)
            .ok_or_else(|| format!("optional trusted cinema tool not configured ({env})"))?;
        let sha = std::env::var(format!("{env}_SHA256"))
            .map_err(|_| format!("trusted cinema executable SHA not configured ({env}_SHA256)"))?;
        if !original.is_absolute() {
            return Err("trusted cinema tools require absolute configured executable paths".into());
        }
        let private = stage.join(if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.into()
        });
        let bytes = snapshot(&original, Some(&private), &sha, MAX_TOOL)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).map_err(io)?
        }
        Ok(Self {
            original,
            private,
            sha,
            bytes,
        })
    }
    fn check(&self) -> Result<(), String> {
        if snapshot(&self.private, None, &self.sha, self.bytes)? != self.bytes {
            return Err("private trusted cinema executable size differs".into());
        }
        Ok(())
    }
    fn finish(&self) -> Result<(), String> {
        self.check()?;
        snapshot(&self.original, None, &self.sha, self.bytes)?;
        fs::remove_file(&self.private).map_err(io)
    }
    fn command(&self) -> Process {
        let mut x = Process::new(&self.private);
        x.stdin(Stdio::null()).env_clear();
        #[cfg(windows)]
        if let Some(v) = std::env::var_os("SystemRoot") {
            x.env("SystemRoot", v);
        }
        x
    }
    fn run(&self, x: &mut Process, max: usize, seconds: u64) -> Result<Vec<u8>, String> {
        self.check()?;
        let b = crate::color::process::capture_strict(x, max, Duration::from_secs(seconds))?;
        self.check()?;
        Ok(b)
    }
}
#[derive(Clone, Debug, PartialEq)]
struct Codestream {
    tile_parts: [u32; 3],
    qcd: Vec<u8>,
}
fn parse_j2k(b: &[u8]) -> Result<Codestream, String> {
    if b.len() < 128
        || b.len() > MAX_FRAME
        || !b.starts_with(&[0xff, 0x4f])
        || !b.ends_with(&[0xff, 0xd9])
    {
        return Err("cinema J2C exact bounded SOC/EOC codestream required".into());
    }
    let mut at = 2;
    let mut siz = false;
    let mut cod = false;
    let mut qcd = None;
    let mut tlm = None;
    let mut com = false;
    while b.get(at..at + 2) != Some(&[0xff, 0x90]) {
        if at > 65536 || at + 4 > b.len() {
            return Err("cinema J2C header extent invalid".into());
        }
        let mark = be16(&b[at..]);
        let n = be16(&b[at + 2..]) as usize;
        if n < 2 || at + 2 + n > b.len() {
            return Err("cinema J2C main header marker extent invalid".into());
        }
        let v = &b[at + 4..at + 2 + n];
        match mark{
 0xff51 if !siz&&at==2=>{if v.len()!=45||be16(v)!=3||[be32(&v[2..]),be32(&v[6..]),be32(&v[10..]),be32(&v[14..]),be32(&v[18..]),be32(&v[22..]),be32(&v[26..]),be32(&v[30..])]!=[2048,1080,0,0,2048,1080,0,0]||be16(&v[34..])!=3||v[36..]!=[11,1,1,11,1,1,11,1,1]{return Err("cinema J2C SIZ must be one unsigned 12-bit XYZ2K tile, zero origins, Rsiz=3".into())}siz=true},
 0xff52 if siz&&!cod=>{if v!=COD{return Err("cinema J2C COD differs from CPRL single-layer 9/7 cinema2K coding profile".into())}cod=true},
 0xff5c if cod&&qcd.is_none()=>{if v.len()!=33||v[0]&31!=2{return Err("cinema J2C QCD requires native scalar-expounded irreversible coding".into())}qcd=Some(v.to_vec())},
 0xff55 if cod&&tlm.is_none()=>{if v.len()!=17||v[..2]!=[0,0x50]||[v[2],v[7],v[12]]!=[0,0,0]{return Err("cinema J2C TLM requires one exact indexed length per component tile part".into())}tlm=Some([be32(&v[3..]),be32(&v[8..]),be32(&v[13..])])},
 0xff64 if siz&&!com=>{if v.len()<2||v.len()>1024{return Err("cinema J2C COM metadata outside bound".into())}com=true},
 _=>return Err("cinema J2C unsupported/duplicate marker; no hidden ROI, component override or packet headers".into())}
        at += 2 + n;
    }
    if !siz || !cod {
        return Err("cinema J2C missing complete native SIZ/COD".into());
    }
    let qcd = qcd.ok_or("cinema J2C missing QCD")?;
    let tlm = tlm.ok_or("cinema J2C missing TLM")?;
    let mut parts = [0; 3];
    for i in 0..3 {
        if at + 14 > b.len()
            || b[at..at + 6] != [0xff, 0x90, 0, 10, 0, 0]
            || b[at + 10] != i as u8
            || b[at + 11] != 3
            || b[at + 12..at + 14] != [0xff, 0x93]
        {
            return Err("cinema J2C exact ordered three tile-part SOT/SOD profile differs".into());
        }
        let n = be32(&b[at + 6..]);
        if n < 15 || n as usize > MAX_COMPONENT || n != tlm[i] || at + n as usize > b.len() - 2 {
            return Err("cinema J2C tile-part length/TLM/component budget differs".into());
        }
        parts[i] = n;
        at += n as usize;
    }
    if at + 2 != b.len() {
        return Err("cinema J2C extra/missing tile part or trailing data".into());
    }
    Ok(Codestream {
        tile_parts: parts,
        qcd,
    })
}
fn xyz_codes(f: &Frame, gamut: usize) -> Result<Vec<u8>, String> {
    if (f.w, f.h) != (W, H) || f.d.len() != W * H * 4 || !matches!(gamut, 0 | 2) {
        return Err(
            "cinema intended display-linear D65 input requires native Rec709/P3D65 2048x1080"
                .into(),
        );
    }
    crate::resource_limits::reserve(N)?;
    let mut m = crate::color::managed::rgb_xyz(gamut);
    // The declared P3 red has x=.680 and y=.320 exactly, so its
    // physical Z coefficient is mathematically zero. Decimal binary
    // cancellation in 1-x-y must not turn that legal saturated primary
    // into a negative XYZ refusal. This is a matrix identity, not clipping.
    if gamut == 2 {
        m[2][0] = 0.;
    }
    let mut out = Vec::with_capacity(N);
    for (i, px) in f.d.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check()
        }
        if px[3] != 1.
            || px[..3]
                .iter()
                .any(|v| !v.is_finite() || !(0. ..=1.).contains(v))
        {
            return Err(format!("cinema display master requires finite opaque intended display gamut 0..1; no clipping at pixel {i}"));
        }
        let xyz = crate::color::managed::mv(m, [px[0] as f64, px[1] as f64, px[2] as f64]);
        for c in xyz {
            let v = c * SCALE;
            if !v.is_finite() || !(0. ..=1.).contains(&v) {
                return Err(
                    "cinema absolute XYZ outside 48-nit display's representable code range".into(),
                );
            }
            let q = v.powf(1. / 2.6) * 4095.;
            if (q - q.floor() - 0.5).abs() <= 1e-10 {
                return Err("cinema XYZ12 ambiguous half-code quantization boundary".into());
            }
            let n = q.round_ties_even() as u16;
            out.extend_from_slice(&(n << 4).to_le_bytes());
        }
    }
    Ok(out)
}
fn codes_digest(raw: &[u8]) -> Result<String, String> {
    if raw.len() != N {
        return Err("cinema decoded XYZ12 complete raster byte extent differs".into());
    }
    let mut h = Sha256::new();
    let mut block = Vec::with_capacity(65536);
    for (i, x) in raw.chunks_exact(2).enumerate() {
        if i % 32768 == 0 {
            crate::guard::check();
            h.update(&block);
            block.clear()
        }
        let n = u16::from_le_bytes([x[0], x[1]]);
        if n & 15 != 0 {
            return Err("cinema native XYZ12 decoded nonzero low fill bits".into());
        }
        block.extend_from_slice(&(n >> 4).to_le_bytes());
    }
    h.update(&block);
    Ok(h.finish_hex())
}
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
struct Quality {
    rmse_codes: f64,
    max_error_codes: u16,
    component_rmse_codes: [f64; 3],
    component_max_error_codes: [u16; 3],
}
fn quality(reference: &[u8], actual: &[u8], rmse: f64, peak: u16) -> Result<Quality, String> {
    if reference.len() != N || actual.len() != N {
        return Err("cinema quality comparison needs complete XYZ12 rasters".into());
    }
    let mut sum = [0u64; 3];
    let mut max = [0u16; 3];
    for (i, (x, y)) in reference
        .chunks_exact(2)
        .zip(actual.chunks_exact(2))
        .enumerate()
    {
        if i % 32768 == 0 {
            crate::guard::check()
        }
        let a = u16::from_le_bytes([x[0], x[1]]);
        let b = u16::from_le_bytes([y[0], y[1]]);
        if (a | b) & 15 != 0 {
            return Err("cinema native XYZ12 quality words have nonzero padding".into());
        }
        let d = (a >> 4).abs_diff(b >> 4);
        let j = i % 3;
        sum[j] += u64::from(d) * u64::from(d);
        max[j] = max[j].max(d);
    }
    let r = sum.map(|n| (n as f64 / (W * H) as f64).sqrt());
    let p = *max.iter().max().unwrap();
    let q = Quality {
        rmse_codes: (sum.iter().sum::<u64>() as f64 / (W * H * 3) as f64).sqrt(),
        max_error_codes: p,
        component_rmse_codes: r,
        component_max_error_codes: max,
    };
    if r.iter().any(|x| *x > rmse) || p > peak {
        return Err(format!("cinema JPEG2000 decoded quality exceeds explicit gate: component RMSE {:?}, peak {p}; no publication",r));
    }
    Ok(q)
}
fn encode(ff: &Trusted, raw: &Path) -> Result<Vec<u8>, String> {
    let mut c = ff.command();
    c.args([
        "-v",
        "error",
        "-nostdin",
        "-xerror",
        "-threads",
        "1",
        "-f",
        "rawvideo",
        "-pixel_format",
        "xyz12le",
        "-video_size",
        "2048x1080",
        "-framerate",
        "24",
        "-i",
    ])
    .arg(raw)
    .args([
        "-frames:v",
        "1",
        "-c:v",
        "libopenjpeg",
        "-pix_fmt",
        "+xyz12le",
        "-format",
        "j2k",
        "-profile",
        "cinema2k",
        "-cinema_mode",
        "2k_24",
        "-irreversible",
        "1",
        "-threads:v",
        "1",
        "-f",
        "image2pipe",
        "-",
    ]);
    ff.run(&mut c, MAX_FRAME, 120)
}
fn decode(ff: &Trusted, path: &Path) -> Result<Vec<u8>, String> {
    let mut c = ff.command();
    c.args([
        "-v",
        "error",
        "-nostdin",
        "-xerror",
        "-err_detect",
        "explode",
        "-threads",
        "1",
        "-f",
        "j2k_pipe",
        "-c:v",
        "jpeg2000",
        "-i",
    ])
    .arg(path)
    .args([
        "-frames:v",
        "1",
        "-pix_fmt",
        "+xyz12le",
        "-c:v",
        "rawvideo",
        "-threads:v",
        "1",
        "-f",
        "rawvideo",
        "-",
    ]);
    let b = ff.run(&mut c, N, 120)?;
    if b.len() != N {
        return Err("cinema native JPEG2000 decode returned incomplete XYZ12 raster".into());
    }
    Ok(b)
}
fn bridge(sdk: &Trusted, op: &str, dir: &Path, mxf: &Path, count: u64) -> Result<Value, String> {
    let mut c = sdk.command();
    c.arg(op).arg(dir).arg(mxf).arg(count.to_string());
    let b = sdk.run(&mut c, 32 << 10, 300)?;
    let r: Value = serde_json::from_slice(&b)
        .map_err(|e| format!("cinema picture SDK invalid bounded JSON: {e}"))?;
    if r["operation"] != op || r["sdk_version"] != SDK || r["edit_units"] != count {
        return Err(
            "cinema picture SDK receipt differs from requested operation/rate/count".into(),
        );
    }
    Ok(r)
}
fn sdk_check(r: &Value, count: u64) -> Result<(String, Vec<u64>), String> {
    let asset = r["asset_uuid"]
        .as_str()
        .filter(|s| valid_uuid(s))
        .ok_or("cinema picture SDK missing actual asset UUID")?;
    if r["width"] != W
        || r["height"] != H
        || r["edit_rate_num"] != 24
        || r["edit_rate_den"] != 1
        || r["components"] != 3
        || r["bits"] != 12
        || r["label_set"] != "SMPTE"
        || r["encrypted"] != false
        || r["uses_hmac"] != false
    {
        return Err("cinema picture SDK actual descriptor/rate/plaintext label differs".into());
    }
    let a = r["index_offsets"]
        .as_array()
        .filter(|v| v.len() == count as usize)
        .ok_or("cinema picture SDK exact index count differs")?;
    let mut offsets = Vec::new();
    for x in a {
        let v = x.as_u64().ok_or("cinema invalid SDK index offset")?;
        if offsets.last().is_some_and(|p| *p >= v) {
            return Err("cinema non-increasing SDK index offsets".into());
        }
        offsets.push(v)
    }
    Ok((asset.into(), offsets))
}
fn fields(b: &[u8]) -> Result<BTreeMap<u16, &[u8]>, String> {
    let mut m = BTreeMap::new();
    let mut at = 0;
    while at < b.len() {
        if at + 4 > b.len() {
            return Err("cinema MXF truncated local set".into());
        }
        let tag = be16(&b[at..]);
        let n = be16(&b[at + 2..]) as usize;
        at += 4;
        let v = b
            .get(at..at + n)
            .ok_or("cinema MXF truncated local-set value")?;
        if m.insert(tag, v).is_some() {
            return Err("cinema MXF duplicate local tag".into());
        }
        at += n
    }
    Ok(m)
}
fn field<'a>(f: &BTreeMap<u16, &'a [u8]>, tag: u16, n: usize) -> Result<&'a [u8], String> {
    f.get(&tag)
        .copied()
        .filter(|v| v.len() == n)
        .ok_or_else(|| format!("cinema MXF missing/invalid local tag {tag:04x}"))
}
fn primer(b: &[u8]) -> Result<(), String> {
    if b.len() < 8 {
        return Err("cinema MXF truncated primer".into());
    }
    let n = be32(b) as usize;
    if n > 2048 || be32(&b[4..]) != 18 || b.len() != 8 + n * 18 {
        return Err("cinema MXF primer extent differs".into());
    }
    let mut tags = BTreeMap::new();
    let mut labels = BTreeSet::new();
    for v in b[8..].chunks_exact(18) {
        if tags.insert(be16(v), &v[2..]).is_some() || !labels.insert(&v[2..]) {
            return Err("cinema MXF duplicate primer mapping".into());
        }
    }
    // Exact pinned SDK mappings for the interpreted source/descriptor/index fields.
    for (tag, key) in [
        (0x3001, "060e2b34010101010406010100000000"),
        (0x3002, "060e2b34010101010406010200000000"),
        (0x3004, "060e2b34010101020601010401020000"),
        (0x3201, "060e2b34010101020401060100000000"),
        (0x3202, "060e2b34010101010401050201000000"),
        (0x3203, "060e2b34010101010401050202000000"),
        (0x320c, "060e2b34010101010401030104000000"),
        (0x3401, "060e2b34010101020401050306000000"),
        (0x3406, "060e2b3401010105040105030b000000"),
        (0x3407, "060e2b3401010105040105030c000000"),
        (0x3f0a, "060e2b34010101050404040205000000"),
        (0x3f0b, "060e2b34010101050530040600000000"),
        (0x3f0c, "060e2b340101010507020103010a0000"),
        (0x3f0d, "060e2b34010101050702020101020000"),
        (0x4401, "060e2b34010101010101151000000000"),
        (0x3c0a, "060e2b34010101010101150200000000"),
        (0x4701, "060e2b34010101020601010402030000"),
        (0x320e, "060e2b34010101010401010101000000"),
        (0x3f05, "060e2b34010101040406020100000000"),
        (0x3f06, "060e2b34010101040103040500000000"),
        (0x3f07, "060e2b34010101040103040400000000"),
        (0x3f08, "060e2b34010101040404040101000000"),
        (0x3f09, "060e2b34010101050404040106000000"),
        (0x3f0e, "060e2b34010101050404040107000000"),
        (0xfff1, "060e2b340101010e040106030e000000"),
        (0xfff2, "060e2b340101010a040106030d000000"),
        (0xfff3, "060e2b340101010a040106030c000000"),
        (0xfff4, "060e2b340101010a040106030b000000"),
        (0xfff5, "060e2b340101010a040106030a000000"),
        (0xfff6, "060e2b340101010a0401060309000000"),
        (0xfff7, "060e2b340101010a0401060308000000"),
        (0xfff8, "060e2b340101010a0401060307000000"),
        (0xfff9, "060e2b340101010a0401060306000000"),
        (0xfffa, "060e2b340101010a0401060305000000"),
        (0xfffb, "060e2b340101010a0401060304000000"),
        (0xfffc, "060e2b340101010a0401060303000000"),
        (0xfffd, "060e2b340101010a0401060302000000"),
        (0xfffe, "060e2b340101010a0401060301000000"),
        (0xffff, "060e2b34010101090601010406100000"),
    ] {
        if tags.get(&tag).copied() != Some(ul(key).as_slice()) {
            return Err(format!("cinema MXF primer mapping differs for {tag:04x}"));
        }
    }
    Ok(())
}
fn rgba(b: &[u8], count: u64) -> Result<([u8; 16], [u8; 16]), String> {
    let f = fields(b)?;
    let sub = field(&f, 0xffff, 24)?;
    if be32(sub) != 1
        || be32(&sub[4..]) != 16
        || field(&f, 0x3001, 8)? != [0, 0, 0, 24, 0, 0, 0, 1]
        || be64(field(&f, 0x3002, 8)?) != count
        || field(&f, 0x3004, 16)? != ul(J2K_CONTAINER)
        || field(&f, 0x3201, 16)? != ul(COMPRESSION)
        || be32(field(&f, 0x3203, 4)?) != W as u32
        || be32(field(&f, 0x3202, 4)?) != H as u32
        || field(&f, 0x320c, 1)? != [0]
        || field(&f, 0x320e, 8)? != [0, 0, 1, 0, 0, 0, 0, 135]
        || field(&f, 0x3401, 16)? != LAYOUT
        || be32(field(&f, 0x3406, 4)?) != 4095
        || be32(field(&f, 0x3407, 4)?) != 0
    {
        return Err("cinema MXF actual RGBA descriptor width/height/rate/XYZ12 layout or reference range differs".into());
    }
    Ok((
        field(&f, 0x3c0a, 16)?.try_into().unwrap(),
        sub[8..].try_into().unwrap(),
    ))
}
fn j2k_descriptor(b: &[u8]) -> Result<([u8; 16], Vec<u8>), String> {
    let f = fields(b)?;
    let qcd = field(&f, 0xfff2, 33)?;
    if be16(field(&f, 0xfffe, 2)?) != 3
        || be16(field(&f, 0xfff5, 2)?) != 3
        || field(&f, 0xfff4, 17)? != [0, 0, 0, 3, 0, 0, 0, 3, 11, 1, 1, 11, 1, 1, 11, 1, 1]
        || field(&f, 0xfff3, 16)? != COD
        || qcd[0] & 31 != 2
        || field(&f, 0xfff1, 16)? != LAYOUT
    {
        return Err("cinema MXF actual JPEG2000 picture subdescriptor profile differs".into());
    }
    for (tag, n) in [
        (0xfffd, 2048),
        (0xfffc, 1080),
        (0xfffb, 0),
        (0xfffa, 0),
        (0xfff9, 2048),
        (0xfff8, 1080),
        (0xfff7, 0),
        (0xfff6, 0),
    ] {
        if be32(field(&f, tag, 4)?) != n {
            return Err("cinema MXF actual JPEG2000 subdescriptor geometry differs".into());
        }
    }
    Ok((field(&f, 0x3c0a, 16)?.try_into().unwrap(), qcd.to_vec()))
}
#[derive(Clone, Copy)]
struct Part {
    at: u64,
    end: u64,
    previous: u64,
    footer: u64,
    header_bytes: u64,
    index_bytes: u64,
    index_sid: u32,
    body_sid: u32,
}
fn partition(b: &[u8], at: u64, end: u64) -> Result<Part, String> {
    if b.len() != 120
        || be16(b) != 1
        || be16(&b[2..]) != 2
        || be32(&b[4..]) != 1
        || be64(&b[8..]) != at
        || be64(&b[52..]) != 0
        || b[64..80] != ul(OP_ATOM)
        || be32(&b[80..]) != 2
        || be32(&b[84..]) != 16
        || b[88..104] != ul(GENERIC)
        || b[104..120] != ul(J2K_CONTAINER)
    {
        return Err("cinema MXF actual SMPTE OP-Atom partition descriptor differs".into());
    }
    if be64(&b[32..]) > 2 << 20 || be64(&b[40..]) > 2 << 20 {
        return Err("cinema MXF partition header/index byte count exceeds bounded physical extent before SDK".into());
    }
    Ok(Part {
        at,
        end,
        previous: be64(&b[16..]),
        footer: be64(&b[24..]),
        header_bytes: be64(&b[32..]),
        index_bytes: be64(&b[40..]),
        index_sid: be32(&b[48..]),
        body_sid: be32(&b[60..]),
    })
}
struct Scan {
    f: File,
    pos: u64,
    end: u64,
    hash: Sha256,
}
impl Scan {
    fn read(&mut self, b: &mut [u8]) -> Result<(), String> {
        if self
            .pos
            .checked_add(b.len() as u64)
            .is_none_or(|n| n > self.end)
        {
            return Err("cinema MXF KLV extent exceeds file".into());
        }
        self.f.read_exact(b).map_err(io)?;
        self.pos += b.len() as u64;
        self.hash.update(b);
        Ok(())
    }
    fn block(&mut self, n: u64) -> Result<Vec<u8>, String> {
        if n > 2 << 20 {
            return Err("cinema MXF KLV block exceeds bound".into());
        }
        let mut b = vec![0; n as usize];
        self.read(&mut b)?;
        Ok(b)
    }
    fn klv(&mut self) -> Result<([u8; 16], u64), String> {
        let mut k = [0; 16];
        self.read(&mut k)?;
        if k[..4] != [6, 14, 43, 52] {
            return Err("cinema MXF KLV key not SMPTE UL".into());
        }
        let mut x = [0];
        self.read(&mut x)?;
        let n = if x[0] & 128 == 0 {
            x[0] as u64
        } else {
            let len = (x[0] & 127) as usize;
            if !(1..=8).contains(&len) {
                return Err("cinema MXF unsupported BER extent".into());
            }
            let mut a = [0; 8];
            self.read(&mut a[8 - len..])?;
            be64(&a)
        };
        if self.pos.checked_add(n).is_none_or(|a| a > self.end) {
            return Err("cinema MXF KLV payload beyond full file".into());
        }
        Ok((k, n))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FrameReceipt {
    ordinal: u64,
    record_frame: Option<u64>,
    codestream_bytes: u64,
    codestream_sha256: String,
    xyz12_u16le_sha256: String,
    reference_xyz12_u16le_sha256: Option<String>,
    tile_part_bytes: [u32; 3],
    quality: Option<Quality>,
}
#[derive(Serialize, PartialEq, Eq)]
struct MxfProof {
    file_bytes: u64,
    file_sha256: String,
    rgba_descriptor_sha256: String,
    j2k_descriptor_sha256: String,
    physical_index_offsets: Vec<u64>,
}
fn vbr_index(b: &[u8], offsets: &[u64]) -> Result<(), String> {
    let f = fields(b)?;
    let count = offsets.len();
    let entries = field(&f, 0x3f0a, 8 + count * 11)?;
    if field(&f, 0x3f0b, 8)? != [0, 0, 0, 24, 0, 0, 0, 1]
        || be64(field(&f, 0x3f0c, 8)?) != 0
        || be64(field(&f, 0x3f0d, 8)?) != count as u64
        || be32(field(&f, 0x3f05, 4)?) != 0
        || be32(field(&f, 0x3f06, 4)?) != 129
        || be32(field(&f, 0x3f07, 4)?) != 1
        || field(&f, 0x3f08, 1)? != [0]
        || field(&f, 0x3f0e, 1)? != [0]
        || field(&f, 0x3f09, 14)? != [0, 0, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0]
        || be32(entries) != count as u32
        || be32(&entries[4..]) != 11
    {
        return Err("cinema MXF actual VBR picture index descriptor/count differs".into());
    }
    for (row, off) in entries[8..].chunks_exact(11).zip(offsets) {
        if row[..3] != [0, 0, 0x80] || be64(&row[3..]) != off - offsets[0] {
            return Err("cinema MXF actual VBR index physical frame offset/flags differ".into());
        }
    }
    Ok(())
}
struct PhysicalUnit {
    bytes: u64,
    sha: String,
    tile_parts: [u32; 3],
}
struct PhysicalMxf {
    proof: MxfProof,
    asset: String,
    qcd: Vec<u8>,
    units: Vec<PhysicalUnit>,
}
/// Validate every physical extent, linkage and essence in Rust before
/// any SDK reader sees this private reviewed source. No native reader
/// receives caller-authored unchecked header/IndexByteCount metadata.
fn scan_mxf(path: &Path, count: u64) -> Result<PhysicalMxf, String> {
    if !(1..=MAX_COUNT).contains(&count) {
        return Err("cinema MXF physical expected count outside bound".into());
    }
    let before = regular_stamp(&fs::symlink_metadata(path).map_err(io)?)?;
    if before.bytes == 0 || before.bytes > count * (MAX_FRAME as u64 + 128) + (2 << 20) {
        return Err("cinema MXF physical file size exceeds bounded essence/metadata profile".into());
    }
    let f = open_regular(path)?;
    if regular_stamp(&f.metadata().map_err(io)?)? != before {
        return Err("cinema MXF guarded physical open changed".into());
    }
    let mut scan = Scan {
        f,
        pos: 0,
        end: before.bytes,
        hash: Sha256::new(),
    };
    let keys = [
        HEADER, BODY, FOOTER, PRIMER, RGBA, J2K_DESC, SOURCE, ESSENCE, INDEX, RIP, FILL,
    ]
    .map(ul);
    let mut h: Option<Part> = None;
    let mut body: Option<Part> = None;
    let mut foot: Option<Part> = None;
    let mut has_primer = false;
    let mut rgba_id = None;
    let mut rgba_sha = None;
    let mut j2k_id = None;
    let mut j2k_sha = None;
    let mut source_id = None;
    let mut asset_uuid = None;
    let mut physical_qcd = None;
    let mut units = Vec::new();
    let mut total = 0u64;
    let mut offsets = Vec::new();
    let mut indexed = false;
    let mut rip = false;
    let mut packets = 0u64;
    while scan.pos < scan.end {
        crate::guard::check();
        packets += 1;
        if rip || packets > count + 4096 {
            return Err("cinema MXF unexpected KLV after RIP or beyond count bound".into());
        }
        let at = scan.pos;
        let (k, n) = scan.klv()?;
        let end = scan.pos + n;
        if k == keys[0] && at == 0 && h.is_none() {
            let x = partition(&scan.block(n)?, at, end)?;
            if x.previous != 0
                || x.index_sid != 0
                || x.body_sid != 0
                || x.index_bytes != 0
                || x.end
                    .checked_add(x.header_bytes)
                    .is_none_or(|v| v > before.bytes)
            {
                return Err("cinema MXF header links differ".into());
            }
            h = Some(x)
        } else if k == keys[3] && h.is_some() && body.is_none() && !has_primer {
            primer(&scan.block(n)?)?;
            has_primer = true
        } else if k == keys[4] && has_primer && body.is_none() && rgba_id.is_none() {
            let b = scan.block(n)?;
            rgba_id = Some(rgba(&b, count)?);
            rgba_sha = Some(sha256_hex(&b))
        } else if k == keys[5] && has_primer && body.is_none() && j2k_id.is_none() {
            let b = scan.block(n)?;
            let (id, qcd) = j2k_descriptor(&b)?;
            j2k_id = Some(id);
            physical_qcd = Some(qcd);
            j2k_sha = Some(sha256_hex(&b))
        } else if k == keys[6] && has_primer && body.is_none() && source_id.is_none() {
            let b = scan.block(n)?;
            let f = fields(&b)?;
            let uuid = field(&f, 0x4401, 32)?[16..]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            if !valid_uuid(&uuid) {
                return Err("cinema MXF source package UMID UUID missing or nil".into());
            }
            asset_uuid = Some(uuid);
            source_id = Some(<[u8; 16]>::try_from(field(&f, 0x4701, 16)?).unwrap())
        } else if k == keys[1]
            && h.is_some()
            && body.is_none()
            && has_primer
            && rgba_id.is_some()
            && j2k_id.is_some()
            && source_id.is_some()
        {
            let x = partition(&scan.block(n)?, at, end)?;
            let first = h.unwrap();
            let ids = rgba_id.unwrap();
            if source_id != Some(ids.0)
                || j2k_id != Some(ids.1)
                || x.previous != first.at
                || x.footer != 0
                || x.header_bytes != 0
                || x.index_bytes != 0
                || x.index_sid != 0
                || x.body_sid != 1
                || first.end.checked_add(first.header_bytes) != Some(at)
            {
                return Err("cinema MXF body/descriptor links differ".into());
            }
            body = Some(x)
        } else if k == keys[7] && body.is_some() && foot.is_none() {
            if units.len() >= count as usize
                || n == 0
                || n > MAX_FRAME as u64
                || scan.pos - at != 20
            {
                return Err("cinema MXF native physical codestream count/length differs".into());
            }
            let b = scan.block(n)?;
            let d = parse_j2k(&b)?;
            if physical_qcd.as_ref() != Some(&d.qcd) {
                return Err(
                    "cinema MXF native physical codestream/descriptor quantization differs".into(),
                );
            }
            total = total
                .checked_add(n)
                .ok_or("cinema MXF physical essence sum overflow")?;
            units.push(PhysicalUnit {
                bytes: n,
                sha: sha256_hex(&b),
                tile_parts: d.tile_parts,
            });
            offsets.push(at)
        } else if k == keys[2]
            && body.is_some()
            && foot.is_none()
            && offsets.len() == count as usize
        {
            let x = partition(&scan.block(n)?, at, end)?;
            if x.previous != body.unwrap().at
                || x.footer != at
                || h.unwrap().footer != at
                || x.header_bytes != 0
                || x.index_sid != 129
                || x.body_sid != 0
            {
                return Err("cinema MXF footer partition links differ".into());
            }
            foot = Some(x)
        } else if k == keys[8] && foot.is_some() && !indexed {
            let x = foot.unwrap();
            if at != x.end || end - at != x.index_bytes {
                return Err("cinema MXF exact footer index extent differs".into());
            }
            vbr_index(&scan.block(n)?, &offsets)?;
            indexed = true
        } else if k == keys[9] && indexed && !rip {
            let b = scan.block(n)?;
            if b.len() != 40
                || be32(&b) != 0
                || be64(&b[4..]) != h.unwrap().at
                || be32(&b[12..]) != 1
                || be64(&b[16..]) != body.unwrap().at
                || be32(&b[24..]) != 0
                || be64(&b[28..]) != foot.unwrap().at
                || be32(&b[36..]) as u64 != end - at
                || end != before.bytes
            {
                return Err("cinema MXF actual terminal random index pack positions differ".into());
            }
            rip = true
        } else if has_primer
            && body.is_none()
            && (k == keys[10] || k[..12] == [6, 14, 43, 52, 2, 83, 1, 1, 13, 1, 1, 1])
            && !keys[..10].contains(&k)
        {
            let b = scan.block(n)?;
            if k != keys[10] {
                let _ = fields(&b)?;
            } // bounded local sets before the SDK
        } else {
            return Err("cinema MXF unsupported, duplicate or out-of-order physical KLV".into());
        }
        if scan.pos != end {
            return Err("cinema MXF KLV native extent did not match read".into());
        }
    }
    if !rip
        || !indexed
        || offsets.len() != count as usize
        || units.len() != count as usize
        || before.bytes <= total
        || before.bytes > total + count * 128 + (2 << 20)
        || scan.f.read(&mut [0]).map_err(io)? != 0
        || regular_stamp(&scan.f.metadata().map_err(io)?)? != before
        || regular_stamp(&fs::symlink_metadata(path).map_err(io)?)? != before
    {
        return Err("cinema MXF actual physical index/codestream/file identity differs".into());
    }
    let proof = MxfProof {
        file_bytes: before.bytes,
        file_sha256: scan.hash.finish_hex(),
        rgba_descriptor_sha256: rgba_sha.ok_or("cinema RGBA descriptor missing")?,
        j2k_descriptor_sha256: j2k_sha.ok_or("cinema J2K descriptor missing")?,
        physical_index_offsets: offsets,
    };
    Ok(PhysicalMxf {
        proof,
        asset: asset_uuid.ok_or("cinema MXF source asset UUID missing")?,
        qcd: physical_qcd.ok_or("cinema MXF physical quantization descriptor missing")?,
        units,
    })
}
fn verify_mxf(
    path: &Path,
    rows: &[FrameReceipt],
    sdk_offsets: &[u64],
    asset: &str,
    qcd: &[u8],
) -> Result<MxfProof, String> {
    let actual = scan_mxf(path, rows.len() as u64)?;
    if actual.asset != asset
        || actual.qcd != qcd
        || actual.proof.physical_index_offsets != sdk_offsets
        || actual.units.len() != rows.len()
    {
        return Err("cinema MXF SDK/physical descriptor or index differs".into());
    }
    for (unit, row) in actual.units.iter().zip(rows) {
        if unit.bytes != row.codestream_bytes
            || unit.sha != row.codestream_sha256
            || unit.tile_parts != row.tile_part_bytes
        {
            return Err("cinema MXF SDK/physical native codestream identity differs".into());
        }
    }
    Ok(actual.proof)
}
fn verify_project(p: &Project) -> Result<(), String> {
    let q = &p.color_pipeline;
    q.validate()?;
    if !p.v10()
        || !q.enabled
        || !q.linear_resample
        || q.is_reference_display_master()
        || !matches!(q.working_gamut, 0 | 2)
        || (p.width as usize, p.height as usize) != (W, H)
        || p.fps != 24.
        || p.ocio_view_delivery.is_some()
        || p.display_finish.is_some()
    {
        return Err("cinema picture requires exact 2048x1080 24/1 current managed Rec709/P3D65, caller-reviewed intended relative-display-linear D65; no automatic display or scene ODT".into());
    }
    if !p.hooks.is_empty()
        || !p.expr_scripts.is_empty()
        || !p.occluders.is_empty()
        || !p.materials.is_empty()
        || !p.lights.is_empty()
        || p.comp3d.is_some()
        || !p.editorial.sequences.is_empty()
        || !p.editorial.sequence_versions.is_empty()
        || !p.editorial.multicams.is_empty()
        || p.external_refs()
            .iter()
            .any(|r| !r.field.starts_with("assets[") && !r.field.starts_with("proxies["))
    {
        return Err("cinema picture requires bounded native project with no unreviewed external rendering dependencies".into());
    }
    crate::media_pins::validate(p)?;
    if p.assets
        .keys()
        .any(|id| !p.editorial.pinned_media.contains_key(id))
    {
        return Err(
            "cinema picture requires every original media asset to be fully content pinned".into(),
        );
    }
    Ok(())
}
fn original_path(p: &Project, a: &crate::model::Asset) -> Result<PathBuf, String> {
    let resolved = crate::deps::resolve_path(p.base_dir.as_deref(), &a.path);
    if resolved.how == crate::deps::How::WindowsStyle {
        return Err("cinema pinned original unavailable in this native path environment".into());
    }
    if crate::media_pins::extension(
        resolved
            .path
            .to_str()
            .ok_or("cinema original path is not valid UTF-8")?,
    )? != crate::media_pins::extension(&a.path)?
    {
        return Err("cinema original extension interpretation differs".into());
    }
    // Do not canonicalize/follow the leaf: the bounded guarded open must
    // observe and refuse a nonregular or symlink replacement itself.
    Ok(resolved.path)
}
fn verify_originals_bounded(p: &Project) -> Result<(), String> {
    verify_project(p)?;
    for (id, a) in &p.assets {
        let pin = &p.editorial.pinned_media[id];
        if snapshot(&original_path(p, a)?, None, &pin.sha256, pin.bytes)? != pin.bytes {
            return Err("cinema actual reviewed original byte extent differs".into());
        }
    }
    Ok(())
}
fn verify_frozen_project(p: &Project) -> Result<(), String> {
    verify_originals_bounded(p)?;
    // Native consumers may use their established hash/probe implementations
    // only on the private regular, size-capped immutable snapshot paths.
    crate::render::original_vfr::validate_project(p)?;
    crate::ext::verified_dpx::validate_project(p)?;
    crate::ext::verified_dng::validate_project(p)?;
    crate::ext::verified_op1a_source::validate_project(p)?;
    crate::ext::flat_exr_aux::validate_project(p)?;
    crate::render::original_vfr::verify_used(p)?;
    crate::ext::flat_exr_aux::verify_crypto_project(p)?;
    Ok(())
}
/// Snapshot exactly the reviewed source assets into the private staging
/// directory. Render from a private project clone and these immutable bytes,
/// not an original's mutable path or an export-mode warm stamp. Rehash the
/// actual user originals and private copies again before publishing.
fn freeze_sources(p: &Project, dir: &Path, budget: u64) -> Result<(Project, u64), String> {
    let total = p
        .editorial
        .pinned_media
        .values()
        .try_fold(0u64, |v, pin| v.checked_add(pin.bytes))
        .ok_or("cinema original snapshot byte extent overflow")?;
    if total > budget {
        return Err("cinema private original snapshot bytes exceed explicit max_work_mib".into());
    }
    fs::create_dir(dir).map_err(io)?;
    let mut frozen = p.clone();
    frozen.proxies.entries.clear();
    let mut deps = BTreeMap::new();
    for (i, (id, asset)) in p.assets.iter().enumerate() {
        crate::guard::check();
        let pin = &p.editorial.pinned_media[id];
        let original = original_path(p, asset)?;
        let dst = dir.join(format!("source_{i:06}.{}", pin.extension));
        if snapshot(&original, Some(&dst), &pin.sha256, pin.bytes)? != pin.bytes {
            return Err("cinema actual immutable original byte extent differs".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dst, fs::Permissions::from_mode(0o400)).map_err(io)?;
        }
        let native = dst
            .to_str()
            .ok_or("cinema native snapshot path is not valid UTF-8")?
            .to_owned();
        let mut dep = p
            .deps
            .as_ref()
            .and_then(|d| d.get(&asset.path))
            .ok_or("cinema original lacks matching dependency identity")?
            .clone();
        dep.rel_path = native.clone();
        dep.abs_hint = native.clone();
        deps.insert(native.clone(), dep);
        frozen
            .assets
            .get_mut(id)
            .ok_or("cinema private asset ID missing")?
            .path = native;
    }
    frozen.deps = Some(deps);
    verify_frozen_project(&frozen)?;
    Ok((frozen, total))
}
fn fixed_work(count: u64) -> u64 {
    count * (MAX_FRAME as u64) * 2 + N as u64 + 2 * MAX_TOOL + (4 << 20)
}
fn bound(a: &Value, k: &str, lo: u64, hi: u64) -> Result<u64, String> {
    a.get(k)
        .and_then(Value::as_u64)
        .filter(|n| (lo..=hi).contains(n))
        .ok_or_else(|| format!("cinema {k} requires an integer {lo}..{hi}"))
}
fn work_cap(a: &Value, count: u64) -> Result<u64, String> {
    let cap = if a.get("max_work_mib").is_some() {
        bound(a, "max_work_mib", 64, 1024)?
    } else {
        512
    } << 20;
    if fixed_work(count) > cap {
        return Err(
            "cinema picture conservative staged work byte budget exceeds max_work_mib".into(),
        );
    }
    Ok(cap)
}
fn publish(dest: &Path, st: Stage, manifest: Value) -> Result<Value, String> {
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let m = st.0.join("manifest.json");
    write(&m, &bytes)?;
    let sha = sha256_hex(&bytes);
    snapshot(&m, None, &sha, 2 << 20)?;
    package::sync_dir(&st.0)?;
    crate::guard::check();
    package::publish(&st.0, dest)?;
    let synced = cfg!(unix) && dest.parent().is_some_and(|p| package::sync_dir(p).is_ok());
    Ok(
        json!({"directory":dest,"manifest":dest.join("manifest.json"),"manifest_sha256":sha,"receipt":manifest,"parent_directory_sync":synced,"project_changed":false}),
    )
}
fn export(s: &mut Session, a: &Value) -> Result<Value, String> {
    if str_arg(a, "input_profile")? != PROFILE {
        return Err(
            "cinema requires explicit reviewed intended display-linear D65 48-nit profile".into(),
        );
    }
    let p = &s.project;
    let start = bound(a, "start_frame", 0, MAX_RECORD - 1)?;
    let count = bound(a, "frame_count", 1, MAX_COUNT)?;
    if start + count > MAX_RECORD {
        return Err("cinema exact record window outside bound".into());
    }
    let cap = work_cap(a, count)?;
    let source_bytes = p
        .editorial
        .pinned_media
        .values()
        .try_fold(0u64, |v, pin| v.checked_add(pin.bytes))
        .ok_or("cinema original snapshot byte extent overflow")?;
    if source_bytes > cap - fixed_work(count) {
        return Err("cinema private original snapshot bytes exceed explicit max_work_mib".into());
    }
    verify_project(p)?;
    let rmse = if a.get("max_component_rmse_codes").is_some() {
        num_arg(a, "max_component_rmse_codes")?
    } else {
        4.
    };
    let peak = if a.get("max_error_codes").is_some() {
        bound(a, "max_error_codes", 1, 128)? as u16
    } else {
        64
    };
    if !(0.01..=8.).contains(&rmse) {
        return Err("cinema max_component_rmse_codes must be 0.01..8".into());
    }
    let dest = package::destination(str_arg(a, "dest_dir")?)?;
    let st = stage(&dest)?;
    let snapshots = st.0.join("original-snapshots");
    let (frozen, snapshot_bytes) = freeze_sources(p, &snapshots, cap - fixed_work(count))?;
    let sdk = Trusted::install(&st.0, "KIMO_ASDCP_PICTURE_BRIDGE", "picture-bridge")?;
    let ff = Trusted::install(&st.0, "KIMO_CINEMA_FFMPEG", "picture-ffmpeg")?;
    let dir = st.0.join("codestreams");
    fs::create_dir(&dir).map_err(io)?;
    let raw = st.0.join("frame.xyz");
    let mut rows = Vec::new();
    let mut qcd = None;
    let mut cache = crate::render::Cache::new();
    cache.export_mode = true;
    for i in 0..count {
        crate::guard::check();
        let record = start + i;
        let t = record as f64 / 24.;
        crate::render::prepare_range(&frozen, &mut cache, t, t)?;
        let frame = crate::render::render_frame_opts(&frozen, t, &cache, true)?;
        let reference = xyz_codes(&frame, p.color_pipeline.working_gamut)?;
        drop(frame);
        let refsha = codes_digest(&reference)?;
        write(&raw, &reference)?;
        let compressed = encode(&ff, &raw)?;
        fs::remove_file(&raw).map_err(io)?;
        let desc = parse_j2k(&compressed)?;
        if qcd.as_ref().is_some_and(|x| x != &desc.qcd) {
            return Err("cinema codestream quantization descriptor varies across frames".into());
        }
        qcd = Some(desc.qcd.clone());
        let path = seek_name(&dir, i as usize);
        write(&path, &compressed)?;
        let sha = sha256_hex(&compressed);
        let n = compressed.len() as u64;
        drop(compressed);
        let actual = decode(&ff, &path)?;
        let qual = quality(&reference, &actual, rmse, peak)?;
        let actual_sha = codes_digest(&actual)?;
        rows.push(FrameReceipt {
            ordinal: i,
            record_frame: Some(record),
            codestream_bytes: n,
            codestream_sha256: sha,
            xyz12_u16le_sha256: actual_sha,
            reference_xyz12_u16le_sha256: Some(refsha),
            tile_part_bytes: desc.tile_parts,
            quality: Some(qual),
        });
    }
    let mxf = st.0.join("picture.mxf");
    bridge(&sdk, "wrap", &dir, &mxf, count)?;
    let r = bridge(&sdk, "verify", &dir, &mxf, count)?;
    let (asset, offsets) = sdk_check(&r, count)?;
    let proof = verify_mxf(
        &mxf,
        &rows,
        &offsets,
        &asset,
        &qcd.ok_or("cinema no codestream descriptor")?,
    )?;
    for x in &rows {
        snapshot(
            &seek_name(&dir, x.ordinal as usize),
            None,
            &x.codestream_sha256,
            x.codestream_bytes,
        )?;
    }
    snapshot(&mxf, None, &proof.file_sha256, proof.file_bytes)?;
    fs::remove_dir_all(&dir).map_err(io)?;
    sdk.finish()?;
    ff.finish()?;
    drop(cache);
    verify_frozen_project(&frozen)?;
    fs::remove_dir_all(&snapshots).map_err(io)?;
    verify_originals_bounded(p)?;
    let manifest = json!({"schema":"kimo.verified-cinema-picture-track.1","file":"picture.mxf","track":proof,"asset_uuid":asset,"edit_rate":[24,1],"record_start_frame":start,"record_end_exclusive":start+count,"edit_units":count,"width":W,"height":H,"input_profile":PROFILE,"input_working_gamut":p.color_pipeline.working_gamut,"white_nits":48,"xyz_normalization_nits":52.37,"gamma":2.6,"explicit_display_interpretation":true,"scene_odt_applied":false,"codestream":"JPEG2000 cinema2K/24 12-bit XYZ lossy irreversible 9/7","quality_limits":{"component_rmse_codes":rmse,"max_error_codes":peak},"frames":rows,"sdk_version":SDK,"sdk_bridge_sha256":sdk.sha,"ffmpeg_sha256":ff.sha,"native_complete_codestream_and_index_verified":true,"private_full_sha_original_snapshot_bytes":snapshot_bytes,"original_snapshot_only_render":true,"reviewed_originals":p.editorial.pinned_media.iter().map(|(id,pin)|json!({"asset_id":id,"bytes":pin.bytes,"sha256":pin.sha256})).collect::<Vec<_>>(),"audio":false,"encrypted":false,"full_dcp":false,"dci_certification":false});
    publish(&dest, st, manifest)
}
fn extract(_s: &mut Session, a: &Value) -> Result<Value, String> {
    let path = Path::new(str_arg(a, "path")?);
    if !path.is_absolute()
        || path
            .extension()
            .and_then(|v| v.to_str())
            .is_none_or(|v| !v.eq_ignore_ascii_case("mxf"))
    {
        return Err(
            "cinema picture extraction requires explicit absolute reviewed MXF source path".into(),
        );
    }
    let sha = str_arg(a, "source_sha256")?;
    let count = bound(a, "edit_units", 1, MAX_COUNT)?;
    let _ = work_cap(a, count)?;
    let dest = package::destination(str_arg(a, "dest_dir")?)?;
    let st = stage(&dest)?;
    let sdk = Trusted::install(&st.0, "KIMO_ASDCP_PICTURE_BRIDGE", "picture-bridge")?;
    let ff = Trusted::install(&st.0, "KIMO_CINEMA_FFMPEG", "picture-ffmpeg")?;
    let local = st.0.join("reviewed-source.mxf");
    let n = snapshot(
        path,
        Some(&local),
        sha,
        count * (MAX_FRAME as u64 + 128) + (2 << 20),
    )?;
    // The foreign MXF is untrusted even with a caller-reviewed hash. Read
    // its actual bounded partition, local sets, essence, footer/index and
    // terminal RIP before any SDK parser can allocate from its metadata.
    let preflight = scan_mxf(&local, count)?;
    if preflight.proof.file_sha256 != sha || preflight.proof.file_bytes != n {
        return Err("cinema MXF physical pre-SDK reviewed identity differs".into());
    }
    let dir = st.0.join("codestreams");
    fs::create_dir(&dir).map_err(io)?;
    let r = bridge(&sdk, "extract", &dir, &local, count)?;
    let (asset, offsets) = sdk_check(&r, count)?;
    let mut qcd = None;
    let mut rows = Vec::new();
    for i in 0..count {
        crate::guard::check();
        let p = seek_name(&dir, i as usize);
        let b = small(&p, MAX_FRAME)?;
        let d = parse_j2k(&b)?;
        if qcd.as_ref().is_some_and(|v| v != &d.qcd) {
            return Err("cinema extracted J2C quantization profile differs across frames".into());
        }
        qcd = Some(d.qcd.clone());
        let hash = sha256_hex(&b);
        let bytes = b.len() as u64;
        drop(b);
        let raw = decode(&ff, &p)?;
        rows.push(FrameReceipt {
            ordinal: i,
            record_frame: None,
            codestream_bytes: bytes,
            codestream_sha256: hash,
            xyz12_u16le_sha256: codes_digest(&raw)?,
            reference_xyz12_u16le_sha256: None,
            tile_part_bytes: d.tile_parts,
            quality: None,
        });
    }
    let proof = verify_mxf(
        &local,
        &rows,
        &offsets,
        &asset,
        &qcd.ok_or("cinema extracted source descriptor missing")?,
    )?;
    if proof.file_sha256 != sha
        || proof.file_bytes != n
        || proof != preflight.proof
        || asset != preflight.asset
    {
        return Err(
            "cinema extracted immutable original or pre-SDK physical identity mismatch".into(),
        );
    }
    for r in &rows {
        snapshot(
            &seek_name(&dir, r.ordinal as usize),
            None,
            &r.codestream_sha256,
            r.codestream_bytes,
        )?;
    }
    snapshot(path, None, sha, n)?;
    snapshot(&local, None, sha, n)?;
    fs::remove_file(&local).map_err(io)?;
    sdk.finish()?;
    ff.finish()?;
    package::sync_dir(&dir)?;
    let manifest = json!({"schema":"kimo.verified-cinema-picture-extraction.1","source_track":proof,"source_asset_uuid":asset,"source_sha256":sha,"edit_rate":[24,1],"edit_units":count,"width":W,"height":H,"codestream":"exact source JPEG2000 cinema2K/24 XYZ12 lossy","codestream_directory":"codestreams","frames":rows,"quality_against_original_uncompressed_source":null,"sdk_version":SDK,"sdk_bridge_sha256":sdk.sha,"ffmpeg_sha256":ff.sha,"all_indexed_source_codestreams_verified":true,"scene_odt_applied":false,"full_dcp":false,"dci_certification":false});
    publish(&dest, st, manifest)
}
pub fn commands() -> Vec<Command> {
    vec![Command{name:"export_verified_cinema_picture_track",mutates:false,description:"Export reviewed display-linear 2K/24 record frames as a plaintext SMPTE cinema picture MXF. Explicit intended display-linear D65 48-nit Rec709/P3D65 input, JPEG2000 with complete lossy XYZ12 quality and physical codestream/index verification. Optional SHA-pinned trusted CineCert 2.13.2/FFmpeg OpenJPEG tools. No hidden color clipping, scene ODT, audio, full DCP or DCI certification.",schema:obj(vec![("dest_dir",s("new absolute picture Track File directory")),("input_profile",json!({"type":"string","enum":[PROFILE]})),("start_frame",json!({"type":"integer","minimum":0,"maximum":MAX_RECORD-1})),("frame_count",json!({"type":"integer","minimum":1,"maximum":MAX_COUNT})),("max_component_rmse_codes",json!({"type":"number","minimum":0.01,"maximum":8,"default":4})),("max_error_codes",json!({"type":"integer","minimum":1,"maximum":128,"default":64})),("max_work_mib",json!({"type":"integer","minimum":64,"maximum":1024,"default":512}))],&["dest_dir","input_profile","start_frame","frame_count"]),run:export},Command{name:"extract_verified_cinema_picture_track",mutates:false,description:"Extract exact reviewed plaintext SMPTE 2K/24 JPEG2000 XYZ12 Track File codestreams into a new directory. Full source SHA, explicit edit unit count, physical KLV/XYZ12 metadata and variable-byte index checked with trusted optional CineCert/FFmpeg; every decoded native code raster hashed, no invented uncompressed-source quality or implicit color transform.",schema:obj(vec![("path",s("absolute reviewed plaintext MXF path")),("source_sha256",s("expected complete original track SHA-256")),("edit_units",json!({"type":"integer","minimum":1,"maximum":MAX_COUNT})),("dest_dir",s("new absolute extraction directory")),("max_work_mib",json!({"type":"integer","minimum":64,"maximum":1024,"default":512}))],&["path","source_sha256","edit_units","dest_dir"]),run:extract}]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn marker(out: &mut Vec<u8>, code: u16, v: &[u8]) {
        out.extend_from_slice(&code.to_be_bytes());
        out.extend_from_slice(&((v.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(v);
    }
    /// Header/extent fixture only; dummy packet payload is not a valid encoder
    /// substitute. Native SDK and actual decoded quality proof test real J2C.
    fn header_fixture() -> Vec<u8> {
        let mut b = vec![0xff, 0x4f];
        let mut siz = 3u16.to_be_bytes().to_vec();
        for n in [2048u32, 1080, 0, 0, 2048, 1080, 0, 0] {
            siz.extend_from_slice(&n.to_be_bytes())
        }
        siz.extend_from_slice(&[0, 3, 11, 1, 1, 11, 1, 1, 11, 1, 1]);
        marker(&mut b, 0xff51, &siz);
        marker(&mut b, 0xff52, &COD);
        let mut q = [0u8; 33];
        q[0] = 0x22;
        marker(&mut b, 0xff5c, &q);
        let mut tlm = vec![0, 0x50];
        for _ in 0..3 {
            tlm.push(0);
            tlm.extend_from_slice(&15u32.to_be_bytes())
        }
        marker(&mut b, 0xff55, &tlm);
        for i in 0..3 {
            b.extend_from_slice(&[0xff, 0x90, 0, 10, 0, 0]);
            b.extend_from_slice(&15u32.to_be_bytes());
            b.extend_from_slice(&[i, 3, 0xff, 0x93, 0]);
        }
        b.extend_from_slice(&[0xff, 0xd9]);
        b
    }
    #[test]
    fn strict_cinema2k_marker_profile_refuses_ambiguous_extent() {
        let b = header_fixture();
        assert_eq!(parse_j2k(&b).unwrap().tile_parts, [15; 3]);
        let at = b.windows(2).position(|v| v == [0xff, 0x90]).unwrap();
        let mut wrong = b.clone();
        wrong[at + 10] = 1;
        assert!(parse_j2k(&wrong).unwrap_err().contains("tile-part"));
        let mut wrong = b.clone();
        wrong[at + 9] = 16;
        assert!(parse_j2k(&wrong).unwrap_err().contains("TLM"));
        let mut wrong = b;
        wrong.push(0);
        assert!(parse_j2k(&wrong).is_err());
    }
}
