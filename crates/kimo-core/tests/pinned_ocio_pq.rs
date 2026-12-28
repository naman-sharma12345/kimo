//! Explicit scene-view to physical Rec2020 display-linear then ST2084 once.
use kimo_core::{color::{pipeline::Pipeline,view_video::{self,Selection,ReferenceBinding,PqViewBinding}},commands::{Session,dispatch},model::Project};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64,Ordering};
struct Temp(PathBuf);
impl Temp{fn new()->Self{static NEXT:AtomicU64=AtomicU64::new(0);let p=std::env::temp_dir().join(format!("kimo-pq-view-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir(&p).unwrap();Self(p)}}
impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
fn managed()->Project{let mut p=Project::default();p.color_pipeline=Pipeline{enabled:true,linear_resample:true,working_gamut:1,input_gamut:1,input_transfer:8,output_gamut:0,output_transfer:1,reference_white:203.,..Default::default()};p}
fn selection()->Selection{serde_json::from_value(json!({"config_path":"view.ocio","source":"SceneRec2020","display":"Reference HDR signal","view":"Pinned linear output","input_gamut":1,"output_gamut":1,"output_transfer":6})).unwrap()}
fn pq()->PqViewBinding{PqViewBinding{output_space:"DisplayLinearRec2020".into(),display_linear_unit_nits:400.,target_peak_nits:1000.}}
fn bind()->ReferenceBinding{ReferenceBinding{config_sha256:"9".repeat(64),reference_white_nits:203.,ocio_version:"2.5.2".into(),pq_display_linear:Some(pq()),hlg_display_linear:None}}
#[test]
fn explicit_pq_units_not_source_white_and_no_inherited_output(){
    let p=managed();let mut s=selection();assert!(!s.is_pinned_pq());s.pinned_reference_binding=Some(bind());
    assert!(s.is_pinned_pq());let d=s.delivery(&p).unwrap();assert_eq!((d.working_gamut,d.input_gamut,d.input_transfer,d.output_gamut,d.output_transfer),(1,1,0,1,6));
    assert_eq!(d.reference_white,400.);assert!(d.mastering.is_none());assert_eq!(p.color_pipeline.reference_white,203.);assert_eq!(p.color_pipeline.input_transfer,8);assert_eq!(p.color_pipeline.output_transfer,1);
    let mut other=p.clone();other.color_pipeline.output_gamut=1;other.color_pipeline.output_transfer=6;
    other.color_pipeline.mastering=Some(serde_json::from_value(json!({"red":[0.708,0.292],"green":[0.17,0.797],"blue":[0.131,0.046],"white":[0.3127,0.329],"min_nits":0.01,"max_nits":600,"max_cll":500,"max_fall":100})).unwrap());
    assert!(s.delivery(&other).unwrap().mastering.is_none());assert!(other.color_pipeline.mastering.is_some());
    let h=kimo_core::color::encode_contract::high(&d,"hevc10").unwrap();assert_eq!((h.primaries,h.transfer_tag,h.matrix,h.range),("bt2020","smpte2084","bt2020nc","tv"));assert!(h.hlg_reference_display.is_none());
    s.pinned_reference_binding.as_mut().unwrap().pq_display_linear.as_mut().unwrap().display_linear_unit_nits=1001.;assert!(s.delivery(&p).is_err());
    s.pinned_reference_binding=Some(bind());s.output_transfer=7;assert!(s.delivery(&p).is_err());
    s.output_transfer=6;let mut stale=p.clone();stale.color_pipeline.reference_white=204.;assert!(s.delivery(&stale).unwrap_err().contains("reference white stale"));
}
#[test]
fn conditional_schema19_and_strict_property_serialization(){
    let d=Temp::new();let config=d.0.join("view.ocio");let text=include_str!("data/pinned_rec2020_display_linear.ocio");std::fs::write(&config,text).unwrap();
    let mut s=Session::new();s.project=managed();let mut sel=selection();sel.config_path=config.to_string_lossy().into_owned();let mut b=bind();b.config_sha256=kimo_core::deps::sha256_hex(text.as_bytes());sel.pinned_reference_binding=Some(b);s.project.ocio_view_delivery=Some(sel);
    assert!(view_video::project_uses_pinned_ocio_pq(&s.project));assert!(view_video::project_uses_pinned_ocio(&s.project));
    let path=d.0.join("pinned-pq.kimo");dispatch(&mut s,"save_project",&json!({"path":path})).unwrap();let mut file:serde_json::Value=serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();assert_eq!(file["kimo"]["schema_version"],19);
    let mut fresh=Session::new();dispatch(&mut fresh,"load_project",&json!({"path":path})).unwrap();assert!(fresh.project.ocio_view_delivery.as_ref().unwrap().is_pinned_pq());
    file["kimo"]["schema_version"]=json!(18);let invalid=d.0.join("schema18.kimo");std::fs::write(&invalid,serde_json::to_vec(&file).unwrap()).unwrap();assert!(dispatch(&mut fresh,"load_project",&json!({"path":invalid})).unwrap_err().contains("requiring schema_version 19"));
    file["kimo"]["schema_version"]=json!(19);file["ocio_view_delivery"]["pinned_reference_binding"]["pq_display_linear"]["target_peak_nits"]=json!(50);std::fs::write(&invalid,serde_json::to_vec(&file).unwrap()).unwrap();assert!(dispatch(&mut fresh,"load_project",&json!({"path":invalid})).is_err());
    let mut p=managed();p.templates.push(kimo_core::ext::templates::Template{name:"pq".into(),params:vec![],ops:vec![json!({"tool":"set_pinned_ocio_pq_view_delivery"})]});assert!(view_video::project_uses_pinned_ocio_pq(&p));
}
#[cfg(not(feature="native-ocio"))]
#[test]
fn unavailable_optional_pq_refuses_without_mutation(){
    let mut s=Session::new();s.project=managed();let before=serde_json::to_value(&s.project).unwrap();
    assert!(dispatch(&mut s,"set_pinned_ocio_pq_view_delivery",&json!({"selection":selection(),"reference_white_nits":203,"pq_display_linear":pq()})).unwrap_err().contains("native-ocio"));assert_eq!(serde_json::to_value(&s.project).unwrap(),before);
}
#[cfg(feature="native-ocio")]
#[test]
fn official_forward_display_identity_destination_not_encoded(){
    use kimo_core::{color::ocio_config,effects::Frame};
    let d=Temp::new();let path=d.0.join("view.ocio");let text=include_str!("data/pinned_rec2020_display_linear.ocio");std::fs::write(&path,text).unwrap();
    let mut sel=selection();sel.config_path=path.to_string_lossy().into_owned();let p=managed();
    if ocio_config::version()!=view_video::PINNED_OCIO_VERSION {assert!(sel.pin_pq(&p,203.,pq()).is_err());return}
    let s=sel.clone().pin_pq(&p,203.,pq()).unwrap();let mut f=Frame{w:1,h:1,d:vec![0.25,0.5,0.75,1.]};s.processor(&p).unwrap().apply(&mut f).unwrap();
    for (got,want) in f.d[..3].iter().zip([0.325,0.45,0.625]){assert!((*got as f64-want).abs()<2e-6,"{got} {want}");}
    let encoded=text.replace("encoding: display-linear","encoding: sdr-video");std::fs::write(&path,encoded).unwrap();assert!(sel.clone().pin_pq(&p,203.,pq()).is_err());
    let encoded=text.replace("encoding: display-linear","encoding: display-linear\n    from_display_reference: !<ExponentTransform> {value: [2,2,2,1]}");std::fs::write(&path,encoded).unwrap();assert!(sel.clone().pin_pq(&p,203.,pq()).is_err());
    let mislabeled=text.replace("encoding: scene-linear","encoding: log");std::fs::write(&path,mislabeled).unwrap();assert!(sel.clone().pin_pq(&p,203.,pq()).is_err());
    std::fs::write(&path,text).unwrap();let mut wrong=pq();wrong.output_space="SceneRec2020".into();assert!(sel.clone().pin_pq(&p,203.,wrong).is_err());
    let mut stale=p.clone();stale.color_pipeline.reference_white=204.;assert!(s.processor(&stale).err().unwrap().contains("reference white stale"));
}
