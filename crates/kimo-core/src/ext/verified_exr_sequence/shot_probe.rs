//! One reviewed spherical lighting probe. Copy through a bounded regular
//! handle, verify its bytes before decode and again before publication.
use super::{hash_ok, input_plate::bounded_fingerprint};
use crate::{
    proxy::Stamp,
    threed::scene_environment::{Environment, Prepared, Projection},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
const MAX_FILE: u64 = 512 << 20;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReviewedProbe {
    pub source_path: String,
    pub bytes: u64,
    pub sha256: String,
    pub projection: Projection,
    pub rotation_degrees: f64,
    pub polar_bins: usize,
}
pub(crate) struct PreparedProbe {
    input: ReviewedProbe,
    stamp: Stamp,
    pub(crate) native: Prepared,
}
impl ReviewedProbe {
    /// Conservative direction bound even if the actual map is mostly black.
    pub(crate) fn direction_bound(&self) -> Result<u64, String> {
        let path = Path::new(&self.source_path);
        if !path.is_absolute()
            || self.source_path.len() > 4096
            || !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exr"))
            || !hash_ok(&self.sha256)
            || !(1..=MAX_FILE).contains(&self.bytes)
        {
            return Err("invalid_reviewed_environment: absolute EXR, exact lowercase SHA256 and 1..512 MiB required".into());
        }
        if !matches!(self.polar_bins, 4 | 8 | 16 | 32 | 64 | 128)
            || !self.rotation_degrees.is_finite()
            || self.rotation_degrees.abs() > 360.
        {
            return Err("invalid_reviewed_environment: polar_bins 4/8/16/32/64/128 and bounded Y rotation [-360,360] required".into());
        }
        Ok(2 * (self.polar_bins as u64).pow(2))
    }
    pub(crate) fn prepare(
        self,
        stage: &Path,
        gamut: usize,
        white: f64,
    ) -> Result<PreparedProbe, String> {
        self.prepare_profile(stage, gamut, white, false)
    }
    pub(crate) fn prepare_escape(
        self,
        stage: &Path,
        gamut: usize,
        white: f64,
    ) -> Result<PreparedProbe, String> {
        self.prepare_profile(stage, gamut, white, true)
    }
    fn prepare_profile(
        self,
        stage: &Path,
        gamut: usize,
        white: f64,
        retain_escape: bool,
    ) -> Result<PreparedProbe, String> {
        self.direction_bound()?;
        let root = stage.join("reviewed-lighting-probe");
        fs::create_dir(&root).map_err(|e| e.to_string())?;
        let result = self.private(&root, gamut, white, retain_escape);
        let cleanup = fs::remove_dir_all(root);
        match (result, cleanup) {
            (Ok(v), Ok(())) => Ok(v),
            (Err(e), _) => Err(e),
            (Ok(_), Err(e)) => Err(format!("remove private reviewed environment snapshot: {e}")),
        }
    }
    fn private(
        self,
        root: &Path,
        gamut: usize,
        white: f64,
        retain_escape: bool,
    ) -> Result<PreparedProbe, String> {
        let copy: PathBuf = root.join("probe.exr");
        let mut file = fs::File::create_new(&copy).map_err(|e| e.to_string())?;
        let f = bounded_fingerprint(
            Path::new(&self.source_path),
            self.bytes,
            MAX_FILE,
            Some(&mut file),
        )?;
        if f.sha256 != self.sha256 {
            return Err("reviewed environment original SHA256 mismatch".into());
        }
        drop(file);
        let environment = Environment {
            source_path: copy
                .to_str()
                .ok_or("invalid UTF-8 private environment snapshot")?
                .to_owned(),
            projection: self.projection,
            rotation_degrees: self.rotation_degrees,
            polar_bins: self.polar_bins,
        };
        let native = if retain_escape {
            Prepared::load_reviewed_escape(&environment, gamut, white)?
        } else {
            Prepared::load_reviewed(&environment, gamut, white)?
        };
        if bounded_fingerprint(&copy, self.bytes, MAX_FILE, None)?.sha256 != self.sha256 {
            return Err("reviewed environment private snapshot SHA256 mismatch".into());
        }
        Ok(PreparedProbe {
            input: self,
            stamp: f.stamp,
            native,
        })
    }
}
impl PreparedProbe {
    pub(crate) fn input(&self) -> &ReviewedProbe {
        &self.input
    }
    pub(crate) fn verify_original(&self) -> Result<(), String> {
        let f = bounded_fingerprint(
            Path::new(&self.input.source_path),
            self.input.bytes,
            MAX_FILE,
            None,
        )?;
        if f.sha256 != self.input.sha256 || f.stamp != self.stamp {
            return Err("reviewed environment original changed before publication".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opaque_reviewed_probe_seals_bytes_and_final_gate_refuses_same_stat_substitution() {
        use exr::meta::attribute::{AttributeValue, Chromaticities, Text};
        use exr::prelude::*;
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let root = Temp(std::env::temp_dir().join(format!(
            "kimo-probe-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir(&root.0).unwrap();
        let encode = |path: &Path, rgb: [f32; 3]| {
            let mut attr = LayerAttributes::named("environment-radiance");
            attr.white_luminance = Some(100.);
            attr.other.insert(
                Text::from("colorInteropID"),
                AttributeValue::Text(Text::from("lin_rec709_scene")),
            );
            let layer = Layer::new(
                (4, 2),
                attr,
                Encoding::UNCOMPRESSED,
                SpecificChannels::rgb(move |_: Vec2<usize>| (rgb[0], rgb[1], rgb[2])),
            );
            let mut image = Image::from_layer(layer);
            image.attributes.chromaticities = Some(Chromaticities {
                red: Vec2(0.64, 0.33),
                green: Vec2(0.30, 0.60),
                blue: Vec2(0.15, 0.06),
                white: Vec2(0.3127, 0.329),
            });
            image.write().non_parallel().to_file(path).unwrap();
        };
        let original = root.0.join("a.exr");
        let decoy = root.0.join("b.exr");
        encode(&original, [2., 0., 0.]);
        encode(&decoy, [0., 0., 2.]);
        let bytes = fs::read(&original).unwrap();
        let replacement = fs::read(&decoy).unwrap();
        assert_eq!(bytes.len(), replacement.len());
        let old = fs::metadata(&original).unwrap().modified().unwrap();
        let input = ReviewedProbe {
            source_path: original.to_str().unwrap().into(),
            bytes: bytes.len() as u64,
            sha256: crate::deps::sha256_hex(&bytes),
            projection: Projection::CellLatlongYUp,
            rotation_degrees: 0.,
            polar_bins: 4,
        };
        let sealed = input.clone().prepare(&root.0, 0, 100.).unwrap();
        sealed.verify_original().unwrap();
        assert!(!root.0.join("reviewed-lighting-probe").exists());
        let integral = sealed.native.spherical_integral();
        assert!(
            (integral[0] - 8. * std::f64::consts::PI).abs() < 1e-12 && integral[1..] == [0., 0.]
        );
        let replace = |bytes: &[u8]| {
            fs::write(&original, bytes).unwrap();
            fs::OpenOptions::new()
                .write(true)
                .open(&original)
                .unwrap()
                .set_times(fs::FileTimes::new().set_modified(old))
                .unwrap();
        };
        replace(&replacement);
        assert_eq!(sealed.native.spherical_integral(), integral);
        assert!(sealed.verify_original().unwrap_err().contains("changed"));
        assert!(input.prepare(&root.0, 0, 100.).is_err());
        assert!(!root.0.join("reviewed-lighting-probe").exists());
        replace(&bytes);
        sealed.verify_original().unwrap();
    }

    #[test]
    fn finite_direction_admission_precedes_opening_probe() {
        let mut p = ReviewedProbe {
            source_path: std::env::temp_dir()
                .join("nonexistent.exr")
                .to_string_lossy()
                .into_owned(),
            bytes: 1,
            sha256: "0".repeat(64),
            projection: Projection::CellLatlongYUp,
            rotation_degrees: 0.,
            polar_bins: 8,
        };
        assert_eq!(p.direction_bound().unwrap(), 128);
        p.polar_bins = 256;
        assert!(p.direction_bound().is_err());
        p.polar_bins = 4;
        p.rotation_degrees = f64::INFINITY;
        assert!(p.direction_bound().is_err());
        p.rotation_degrees = 0.;
        p.source_path = "relative.exr".into();
        assert!(p.direction_bound().is_err());
    }
}
