use kimo_core::color::metadata::Mastering;
fn m()->Mastering{Mastering{red:[0.68,0.32],green:[0.265,0.69],blue:[0.15,0.06],white:[0.3127,0.329],min_nits:0.005,max_nits:1000.,max_cll:1000,max_fall:400}}
#[test]fn units(){assert_eq!(m().x265().unwrap(),"hdr10=1:master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,50):max-cll=1000,400")}
#[test]fn hostile_metadata(){let mut x=m();x.max_fall=1001;assert!(x.validate().is_err());x=m();x.min_nits=f64::NAN;assert!(x.validate().is_err());x=m();x.red=[1.,1.];assert!(x.validate().is_err());x=m();x.max_nits=20000.;assert!(x.validate().is_err());x=m();x.blue=x.red;assert!(x.validate().is_err());}
#[test]fn mastering_white_triangle_and_quantization(){let mut x=m();x.white=[0.1,0.1];assert!(x.validate().is_err());x=m();x.min_nits=1.;x.max_nits=1.00000001;assert!(x.x265().is_err());x=m();std::mem::swap(&mut x.red,&mut x.blue);assert!(x.validate().is_ok());assert!(x.x265().is_ok());}
#[test]fn unrepresentable_mastering_rejected_before_mutation(){use kimo_core::commands::{Session,dispatch};use serde_json::json;let mut s=Session::new();dispatch(&mut s,"set_color_pipeline",&json!({"settings":{"enabled":true,"output_gamut":1,"output_transfer":6}})).unwrap();let mut x=m();x.min_nits=1.;x.max_nits=1.00000001;assert!(dispatch(&mut s,"set_hdr_mastering",&json!({"metadata":x})).is_err());assert!(s.project.color_pipeline.mastering.is_none());}

#[path="support/owned_media_temp.rs"]
mod owned_media_temp;

// Exact-rational witnesses independently chosen on the xy lattice:
// the first valid blue y=9/1,000,000 rounds to integer y=0;
// [680011,319997]/1,000,000 passes the historical float tolerance but
// signals x+y=50001; the last white is strictly within the source triangle
// (edge crosses [1.0113e-8,0.302559221613,0.001440768274]), yet after
// rounding to (33902,16088) its first integer edge cross is -13000.
fn invalid_signals()->[(Mastering,&'static str);3]{
    let mut zero=m();zero.blue=[0.15,0.000009];
    let mut over=m();over.red=[0.680011,0.319997];
    let mut outside=m();outside.white=[0.6780331441,0.321753558];
    [(zero,"mastering xy outside physical triangle after SEI quantization"),
     (over,"mastering xy outside physical triangle after SEI quantization"),
     (outside,"mastering primary triangle or white invalid after SEI quantization")]
}

#[test]
fn ordinary_mastering_signal_quantization_refuses_impossible_xy_and_white(){
    for (bad,error) in invalid_signals(){
        // Historical projects remain readable; signaling is the strict gate.
        assert!(bad.validate().is_ok(),"{bad:?}");
        assert_eq!(bad.x265().unwrap_err(),error);
    }
    // An exactly representable white on the red-green edge (positive or
    // negative primary winding) is inside the closed integer triangle.
    let mut edge=m();edge.white=[0.4725,0.505];
    edge.max_cll=0;edge.max_fall=0; // existing ordinary unknown convention
    let normal=edge.x265().unwrap();
    assert_eq!(normal,"hdr10=1:master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(23625,25250)L(10000000,50):max-cll=0,0");
    std::mem::swap(&mut edge.red,&mut edge.blue);
    assert_eq!(edge.x265().unwrap(),"hdr10=1:master-display=G(13250,34500)B(34000,16000)R(7500,3000)WP(23625,25250)L(10000000,50):max-cll=0,0");
}

#[test]
fn explicit_ordinary_mastering_setters_refuse_bad_signal_transactionally(){
    use kimo_core::commands::{Session,dispatch};
    use serde_json::json;
    let mut ss=Session::new();
    dispatch(&mut ss,"set_color_pipeline",&json!({"settings":{"enabled":true,"output_gamut":1,"output_transfer":6}})).unwrap();
    dispatch(&mut ss,"set_hdr_mastering",&json!({"metadata":m()})).unwrap();
    let before=serde_json::to_vec(&ss.project).unwrap();
    let undo=ss.undo.len();
    for (bad,error) in invalid_signals(){
        assert_eq!(dispatch(&mut ss,"set_hdr_mastering",&json!({"metadata":bad})).unwrap_err(),error);
        assert_eq!(dispatch(&mut ss,"set_color_pipeline",&json!({"settings":{"enabled":true,"output_gamut":1,"output_transfer":6,"reference_white":203,"mastering":bad}})).unwrap_err(),error);
        assert_eq!(serde_json::to_vec(&ss.project).unwrap(),before);
        assert_eq!(ss.undo.len(),undo);
    }
}

#[test]
fn historical_invalid_signal_loads_but_export_preserves_existing_master(){
    use kimo_core::commands::{Session,dispatch};
    use serde_json::json;
    use std::fs;
    let d=owned_media_temp::reserve("kimo-ordinary-hdr-metadata");
    struct Clean(std::path::PathBuf);
    impl Drop for Clean {fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    let d=Clean(d);
    let mut ss=Session::new();
    dispatch(&mut ss,"project_set",&json!({"width":32,"height":32,"fps":25})).unwrap();
    let tr=dispatch(&mut ss,"add_track",&json!({})).unwrap()["track_id"].clone();
    dispatch(&mut ss,"add_clip",&json!({"track_id":tr,"source_type":"solid","start":0,"duration":0.08})).unwrap();
    dispatch(&mut ss,"set_color_pipeline",&json!({"settings":{"enabled":true,"output_gamut":1,"output_transfer":6}})).unwrap();
    // Simulate legacy saved data, without the new explicit setter validation.
    let (bad,error)=invalid_signals().into_iter().last().unwrap();
    ss.project.color_pipeline.mastering=Some(bad.clone());
    let project=d.0.join("old.kimo");
    dispatch(&mut ss,"save_project",&json!({"path":project})).unwrap();
    let mut fresh=Session::new();
    dispatch(&mut fresh,"load_project",&json!({"path":project})).unwrap();
    assert_eq!(fresh.project.color_pipeline.mastering,Some(bad));
    let before=serde_json::to_vec(&fresh.project).unwrap();
    let undo=fresh.undo.len();
    let old=d.0.join("existing.mp4");
    fs::write(&old,b"previous completed movie").unwrap();
    for name in ["existing.mp4","new.mp4"]{
        let output=d.0.join(name);
        assert_eq!(dispatch(&mut fresh,"export_high_bit",&json!({"path":output,"format":"hevc10"})).unwrap_err(),error);
    }
    assert_eq!(fs::read(old).unwrap(),b"previous completed movie");
    assert!(!d.0.join("new.mp4").exists());
    assert_eq!(fs::read_dir(&d.0).unwrap().count(),2);
    assert_eq!(serde_json::to_vec(&fresh.project).unwrap(),before);
    assert_eq!(fresh.undo.len(),undo);
}
