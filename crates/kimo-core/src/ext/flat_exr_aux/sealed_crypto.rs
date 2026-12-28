//! Immutable, content-bound Cryptomatte picture + rank checkout. Share the
//! guarded exact-extent reader used by reviewed registered shot production.
//! Random access SDK-style EXR readers consume only private snapshots, not
//! originals that might be replaced after a separate digest or cache check.
use crate::{
    color::exr_channels::{self, CryptoLayer, SequenceFrameSpec},
    effects::Frame,
    ext::verified_exr_sequence::input_plate::bounded_fingerprint,
    proxy::Fingerprint,
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
pub(crate) const MAX_BYTES: u64 = 4 << 30;

pub(crate) struct Original<'a> {
    pub path: &'a Path,
    pub bytes: u64,
    pub sha256: &'a str,
}
pub(crate) struct ReviewSpec<'a> {
    pub dims: (usize, usize),
    pub associated: bool,
    pub gamut: usize,
    pub white: f64,
    pub part: usize,
    pub layer: &'a str,
    /// Some only for the new reviewed shot turnover's strict ordinary frame
    /// and full sidecar profile. Existing still bindings can use matching
    /// cropped rank data and camera registration as before.
    pub sequence: Option<&'a SequenceFrameSpec>,
}
pub(crate) struct Review {
    pub beauty: Frame,
    pub crypto: CryptoLayer,
    pub beauty_fp: Fingerprint,
    pub aux_fp: Fingerprint,
}
struct Stage(PathBuf);
impl Stage {
    fn new() -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..64 {
            crate::guard::check();
            let dir = std::env::temp_dir().join(format!(
                "kimo-sealed-crypto-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(format!(
                        "create private registered Cryptomatte snapshot: {e}"
                    ))
                }
            }
        }
        Err("cannot allocate unique private registered Cryptomatte snapshot".into())
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
pub(crate) fn checked(
    original: &Original<'_>,
    output: Option<&mut dyn Write>,
) -> Result<Fingerprint, String> {
    let fp = bounded_fingerprint(original.path, original.bytes, MAX_BYTES, output)?;
    if fp.sha256 != original.sha256 {
        return Err(
            "registered Cryptomatte original content identity differs from reviewed SHA256".into(),
        );
    }
    Ok(fp)
}
fn snapshot(original: &Original<'_>, target: &Path) -> Result<Fingerprint, String> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(|e| e.to_string())?;
    let fp = checked(original, Some(&mut file))?;
    file.flush().map_err(|e| e.to_string())?;
    Ok(fp)
}
fn verify_after(original: &Original<'_>, copy: &Path, before: &Fingerprint) -> Result<(), String> {
    let current = checked(original, None)?;
    if current.stamp != before.stamp {
        return Err("registered Cryptomatte original changed during sealed decode".into());
    }
    let copy_fp = bounded_fingerprint(copy, original.bytes, MAX_BYTES, None)?;
    if copy_fp.sha256 != original.sha256 {
        return Err("sealed registered EXR snapshot changed during native decode".into());
    }
    Ok(())
}
pub(crate) fn review(
    beauty: Original<'_>,
    aux: Original<'_>,
    spec: ReviewSpec<'_>,
) -> Result<Review, String> {
    if beauty
        .bytes
        .checked_add(aux.bytes)
        .is_none_or(|n| n > MAX_BYTES)
    {
        return Err(
            "registered Cryptomatte pair exceeds aggregate 4 GiB encoded byte budget".into(),
        );
    }
    let stage = Stage::new()?;
    let beauty_copy = stage.0.join("beauty.exr");
    let aux_copy = stage.0.join("crypto.exr");
    let beauty_fp = snapshot(&beauty, &beauty_copy)?;
    let aux_fp = snapshot(&aux, &aux_copy)?;
    let (picture, reg) = if let Some(sequence) = spec.sequence {
        let budget =
            usize::try_from(crate::resource_limits::current().memory_bytes).unwrap_or(usize::MAX);
        // Ordinary verified decoder has already established full square-pixel
        // scene-linear registration and exact allowed source clock. Retain
        // its actual registration, not a second static profile which forbids
        // even matching frame and rate tags.
        let verified =
            exr_channels::verified_sequence_registered_frame(&beauty_copy, sequence, budget)?;
        exr_channels::verify_crypto_shot_header(&aux_copy, spec.part, spec.layer, spec.dims)?;
        verified
    } else {
        exr_channels::registered_beauty(
            &beauty_copy,
            spec.dims,
            spec.associated,
            spec.gamut,
            spec.white,
            true,
        )?
    };
    let (crypto, aux_reg) =
        exr_channels::registered_crypto(&aux_copy, spec.part, spec.layer, spec.dims, &picture)?;
    if aux_reg != reg {
        return Err("Cryptomatte display windows or camera/world-to-NDC matrices disagree".into());
    }
    // Always recheck exact current originals after consuming our private
    // snapshots, and verify the snapshots themselves before retaining words.
    verify_after(&beauty, &beauty_copy, &beauty_fp)?;
    verify_after(&aux, &aux_copy, &aux_fp)?;
    Ok(Review {
        beauty: picture,
        crypto,
        beauty_fp,
        aux_fp,
    })
}
