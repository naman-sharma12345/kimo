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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let d = std::env::temp_dir().join(format!(
                "kimo-reviewed-texture-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&d).unwrap();
            Self(d)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn write(path: &Path, rgb: [u16; 3]) {
        use tiff::encoder::{colortype::RGB16, TiffEncoder};
        let mut enc = TiffEncoder::new(fs::File::create(path).unwrap()).unwrap();
        enc.write_image::<RGB16>(1, 1, &rgb).unwrap();
    }
    #[test]
    fn reviewed_displacement_consumes_frozen_scalar_after_same_stat_substitution_then_refuses_final_gate() {
        use crate::threed::scene_displacement::{Binding,Plan};
        let d=Temp::new();let original_map=d.0.join("height.tiff");let alternate=d.0.join("flat.tiff");
        write(&original_map,[65535;3]);write(&alternate,[0;3]);
        let original=fs::read(&original_map).unwrap();let substitute=fs::read(&alternate).unwrap();
        assert_eq!(original.len(),substitute.len());
        let stamp=fs::metadata(&original_map).unwrap().modified().unwrap();
        let entry:ReviewedTexture=serde_json::from_value(serde_json::json!({
            "source_path":original_map,"bytes":original.len(),"sha256":crate::deps::sha256_hex(&original),"domain":{"kind":"data"}
        })).unwrap();
        let v=|p:[f64;3],uv:[f64;2]|serde_json::json!({"position":p,"normal":[0,0,-1],"uv":uv,"tangent":[1,0,0,-1]});
        let mut scene:crate::threed::scene::Scene=serde_json::from_value(serde_json::json!({
            "sources":[{"kind":"stream","stream":{"vertices":[v([0.,0.,0.],[0.,0.]),v([1.,0.,0.],[1.,0.]),v([1.,1.,0.],[1.,1.]),v([0.,1.,0.],[0.,1.])],"indices":[[0,2,1],[0,3,2]]}}],
            "nodes":[{"source":0,"world":[[1,0,0,0],[0,1,0,0],[0,0,1,2],[0,0,0,1]],"material":0}],
            "materials":[{"albedo":[1,1,1],"metallic":0,"roughness":0.5,"base":null,"metal_rough":null,"occlusion":null,"normal":null,"ao_strength":1,"normal_scale":1,"double_sided":false}],
            "lights":[],"camera":{"eye":[0,0,0],"pan":0,"tilt":0,"roll":0,"sensor_height":1,"focal_length":1,"near":0.1}
        })).unwrap();
        let binding:Binding=serde_json::from_value(serde_json::json!({"source":0,"map":0,"subdivisions":2,"amplitude":0.5,"midlevel":0,"direction":{"kind":"constant","unit":[0,0,-1]}})).unwrap();
        let plan=Plan::new(&scene,&[binding],1,1).unwrap();
        let mut prepared=ReviewedTextures::new(vec![entry.clone()]).unwrap().prepare(&d.0,0).unwrap();
        fs::write(&original_map,&substitute).unwrap();
        fs::OpenOptions::new().write(true).open(&original_map).unwrap().set_times(fs::FileTimes::new().set_modified(stamp)).unwrap();
        let stats=plan.apply(&mut scene,&prepared.set).unwrap();
        let crate::threed::scene::Source::Stream{stream}=&scene.sources[0]else{panic!("expected actual displaced stream")};
        assert_eq!(stream.indices.len(),8);
        assert!(stream.vertices.iter().all(|p|p.position[2]==-0.5),"displacement uses frozen white map, not replacement");
        assert_eq!(stats.actual_map_texel_fetches,36);assert_eq!(stats.actual_unique_scalar_validation_texels,1);
        prepared.set=TextureSet::prepare(&[],0).unwrap();
        assert!(prepared.verify_originals().unwrap_err().contains("changed"));
        assert!(ReviewedTextures::new(vec![entry]).unwrap().prepare(&d.0,0).is_err());
    }
    #[test]
    fn reviewed_texture_prepared_snapshot_survives_same_stat_substitution_but_final_gate_refuses() {
        let d = Temp::new();
        let red = d.0.join("red.tiff");
        let blue = d.0.join("blue.tiff");
        write(&red, [65535, 0, 0]);
        write(&blue, [0, 0, 65535]);
        let original = fs::read(&red).unwrap();
        let substitute = fs::read(&blue).unwrap();
        assert_eq!(original.len(), substitute.len());
        let old = fs::metadata(&red).unwrap().modified().unwrap();
        let entry: ReviewedTexture = serde_json::from_value(serde_json::json!({
            "source_path":red,"bytes":original.len(),"sha256":crate::deps::sha256_hex(&original),
            "domain":{"kind":"color","gamut_id":0,"transfer":"linear"}
        }))
        .unwrap();
        let prepared = ReviewedTextures::new(vec![entry.clone()])
            .unwrap()
            .prepare(&d.0, 0)
            .unwrap();
        assert!(!d.0.join("reviewed-material-textures").exists());
        prepared.verify_originals().unwrap();
        let replace = |bytes: &[u8]| {
            fs::write(&red, bytes).unwrap();
            fs::OpenOptions::new()
                .write(true)
                .open(&red)
                .unwrap()
                .set_times(fs::FileTimes::new().set_modified(old))
                .unwrap();
        };
        replace(&substitute);
        assert_eq!(fs::metadata(&red).unwrap().modified().unwrap(), old);
        // Actual native geometry shading uses the frozen red mip set, never
        // a freshly reopened named blue substitute.
        let vertex = |p: [f64; 3]| serde_json::json!({"position":p,"normal":[0,0,-1],"uv":[0.5,0.5],"tangent":[1,0,0,-1]});
        let scene:crate::threed::scene::Scene=serde_json::from_value(serde_json::json!({
            "sources":[{"kind":"stream","stream":{"vertices":[vertex([-3.,-3.,0.]),vertex([3.,-3.,0.]),vertex([3.,3.,0.]),vertex([-3.,3.,0.])],"indices":[[0,2,1],[0,3,2]]}}],
            "nodes":[{"source":0,"world":[[1,0,0,0],[0,1,0,0],[0,0,1,2],[0,0,0,1]],"material":0}],
            "materials":[{"albedo":[1,1,1],"metallic":0,"roughness":0.5,"base":{"image":0,"wrap_s":"clamp","wrap_t":"clamp","linear":true},"metal_rough":null,"occlusion":null,"normal":null,"ao_strength":1,"normal_scale":1,"double_sided":false}],
            "lights":[],"camera":{"eye":[0,0,0],"pan":0,"tilt":0,"roll":0,"sensor_height":1,"focal_length":1,"near":0.1}
        })).unwrap();
        let opts: crate::threed::scene_beauty::Options = serde_json::from_value(
            serde_json::json!({"ambient_irradiance":vec![std::f64::consts::PI;3],"pixel_grid":1}),
        )
        .unwrap();
        let out = crate::threed::scene_beauty::render_textured(&scene, 1, 1, &opts, &prepared.set)
            .unwrap();
        assert_eq!(out.associated_rgba[3], 1.);
        assert!((out.associated_rgba[0] - 1.).abs() < 1e-6 && out.associated_rgba[2] < 1e-6);
        assert!(prepared.verify_originals().unwrap_err().contains("changed"));
        assert!(ReviewedTextures::new(vec![entry])
            .unwrap()
            .prepare(&d.0, 0)
            .is_err());
        assert!(!d.0.join("reviewed-material-textures").exists());
        // A→B→A is harmless to already-decoded exact snapshot data.
        replace(&original);
        prepared.verify_originals().unwrap();
    }
}
