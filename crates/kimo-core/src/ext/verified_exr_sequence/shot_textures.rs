//! Reviewed opaque lookdev maps for a verified registered CG shot. Decode
//! only exact SHA-bound private TIFF snapshots into the existing native mip
//! set, once per shot. Original paths remain live only for final verification.
use super::{hash_ok, input_plate::bounded_fingerprint};
use crate::{
    proxy::Stamp,
    threed::scene_texture::{Domain, Source, TextureInput, TextureSet, Transform},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

const MAX_FILES: usize = 16;
const MAX_FILE: u64 = 512 << 20;
const MAX_TOTAL: u64 = 1 << 30;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReviewedTexture {
    pub source_path: String,
    pub bytes: u64,
    pub sha256: String,
    pub domain: Domain,
    #[serde(default)]
    pub transform: Transform,
}

pub(crate) struct ReviewedTextures {
    inputs: Vec<ReviewedTexture>,
}
pub(crate) struct PreparedTextures {
    inputs: Vec<ReviewedTexture>,
    stamps: Vec<Stamp>,
    pub(crate) set: TextureSet,
}

impl ReviewedTextures {
    pub(crate) fn new(inputs: Vec<ReviewedTexture>) -> Result<Self, String> {
        if !(1..=MAX_FILES).contains(&inputs.len()) {
            return Err("reviewed shot textures require 1..16 reviewed maps".into());
        }
        let mut aggregate = 0u64;
        for entry in &inputs {
            let path = Path::new(&entry.source_path);
            if !path.is_absolute()
                || !path.extension().is_some_and(|x| {
                    x.eq_ignore_ascii_case("tif") || x.eq_ignore_ascii_case("tiff")
                })
                || entry.source_path.len() > 4096
                || entry.bytes == 0
                || entry.bytes > MAX_FILE
                || !hash_ok(&entry.sha256)
            {
                return Err("reviewed shot texture requires absolute TIFF, exact bytes 1..512 MiB and lowercase SHA256".into());
            }
            aggregate = aggregate
                .checked_add(entry.bytes)
                .filter(|n| *n <= MAX_TOTAL)
                .ok_or("limit_exceeded: reviewed texture aggregate encoded bytes >1 GiB")?;
        }
        Ok(Self { inputs })
    }

    pub(crate) fn len(&self) -> usize {
        self.inputs.len()
    }

    pub(crate) fn prepare(self, stage: &Path, gamut: usize) -> Result<PreparedTextures, String> {
        // OutputSequence uses a private no-clobber stage. These intermediates
        // never enter its final member manifest or editable source provenance.
        let root = stage.join("reviewed-material-textures");
        fs::create_dir(&root).map_err(|e| e.to_string())?;
        let result = self.prepare_private(&root, gamut);
        let cleanup = fs::remove_dir_all(&root);
        match (result, cleanup) {
            (Ok(p), Ok(())) => Ok(p),
            (Err(e), _) => Err(e),
            (Ok(_), Err(e)) => Err(format!("remove private reviewed texture snapshots: {e}")),
        }
    }

    fn prepare_private(self, root: &Path, gamut: usize) -> Result<PreparedTextures, String> {
        let mut copies = Vec::<PathBuf>::with_capacity(self.inputs.len());
        let mut stamps = Vec::with_capacity(self.inputs.len());
        let mut native = Vec::with_capacity(self.inputs.len());
        for (i, entry) in self.inputs.iter().enumerate() {
            crate::guard::check();
            let copy = root.join(format!("map_{i:02}.tiff"));
            let mut out = fs::File::create_new(&copy).map_err(|e| e.to_string())?;
            let fingerprint = bounded_fingerprint(
                Path::new(&entry.source_path),
                entry.bytes,
                MAX_FILE,
                Some(&mut out),
            )?;
            if fingerprint.sha256 != entry.sha256 {
                return Err("reviewed shot texture original SHA256 mismatch".into());
            }
            // Close the snapshot writer before the existing strict TIFF decoder
            // reopens this private immutable copy.
            drop(out);
            stamps.push(fingerprint.stamp);
            native.push(TextureInput {
                source: Source::Tiff {
                    path: copy
                        .to_str()
                        .ok_or("invalid UTF-8 private texture snapshot")?
                        .to_owned(),
                },
                domain: entry.domain,
                transform: entry.transform,
            });
            copies.push(copy);
        }
        let set = TextureSet::prepare(&native, gamut)?;
        // Exact consumed copy, not merely its original path or TIFF stamp.
        for (entry, copy) in self.inputs.iter().zip(copies) {
            let f = bounded_fingerprint(&copy, entry.bytes, MAX_FILE, None)?;
            if f.sha256 != entry.sha256 {
                return Err("reviewed shot texture private snapshot SHA256 mismatch".into());
            }
        }
        Ok(PreparedTextures {
            inputs: self.inputs,
            stamps,
            set,
        })
    }
}

impl PreparedTextures {
    pub(crate) fn inputs(&self) -> &[ReviewedTexture] {
        &self.inputs
    }
    pub(crate) fn verify_originals(&self) -> Result<(), String> {
        for (entry, stamp) in self.inputs.iter().zip(&self.stamps) {
            crate::guard::check();
            let f =
                bounded_fingerprint(Path::new(&entry.source_path), entry.bytes, MAX_FILE, None)?;
            if f.sha256 != entry.sha256 || &f.stamp != stamp {
                return Err("reviewed shot texture original changed before publication".into());
            }
        }
        Ok(())
    }
}
