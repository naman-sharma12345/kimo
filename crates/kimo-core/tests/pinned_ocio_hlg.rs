//! Explicit nominal Rec2020 display-linear to BT.2100 reference HLG.
use kimo_core::{color::{pipeline::Pipeline,view_video::{self,Selection,ReferenceBinding,HlgViewBinding,PqViewBinding}},commands::{Session,dispatch},model::Project};
use serde_json::json;
use std::{path::PathBuf,sync::atomic::{AtomicU64,Ordering}};
struct Temp(PathBuf);
impl Temp{fn new()->Self{static NEXT:AtomicU64=AtomicU64::new(0);let p=std::env::temp_dir().join(format!("kimo-hlg-view-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir(&p).unwrap();Self(p)}}
impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
fn managed()->Project{let mut p=Project::default();p.color_pipeline=Pipeline{enabled:true,linear_resample:true,working_gamut:1,input_gamut:1,input_transfer:8,output_gamut:1,output_transfer:6,reference_white:203.,..Default::default()};p}
fn selection()->Selection{serde_json::from_value(json!({"config_path":"view.ocio","source":"SceneRec2020","display":"Reference HDR signal","view":"Pinned linear output","input_gamut":1,"output_gamut":1,"output_transfer":7})).unwrap()}
fn hlg()->HlgViewBinding{HlgViewBinding{output_space:"DisplayLinearRec2020".into(),display_linear_unit_nits:400.,target_peak_nits:1000.}}
fn bind()->ReferenceBinding{ReferenceBinding{config_sha256:"9".repeat(64),reference_white_nits:203.,ocio_version:"2.5.2".into(),pq_display_linear:None,hlg_display_linear:Some(hlg())}}
#[test]
fn reference_hlg_tags_are_post_view_and_units_not_source_white(){
    let mut p=managed();p.color_pipeline.mastering=Some(serde_json::from_value(json!({"red":[0.708,0.292],"green":[0.17,0.797],"blue":[0.131,0.046],"white":[0.3127,0.329],"min_nits":0.01,"max_nits":600,"max_cll":500,"max_fall":100})).unwrap());
    let mut s=selection();s.pinned_reference_binding=Some(bind());let d=s.delivery(&p).unwrap();
    assert_eq!((d.working_gamut,d.input_gamut,d.input_transfer,d.output_gamut,d.output_transfer),(1,1,0,1,7));
    assert_eq!(d.reference_white,400.);assert_eq!(d.hlg_reference_peak_nits,Some(1000.));assert!(d.hlg_input_reference_peak_nits.is_none());assert!(d.mastering.is_none());assert!(p.color_pipeline.mastering.is_some());assert_eq!(p.color_pipeline.reference_white,203.);
    let c=kimo_core::color::encode_contract::high(&d,"hevc10").unwrap();assert_eq!((c.primaries,c.transfer_tag,c.matrix,c.range),("bt2020","arib-std-b67","bt2020nc","tv"));
    let h=c.hlg_reference_display.unwrap();assert_eq!((h.peak_nits,h.reference_white_nits,h.black_nits,h.system_gamma),(1000.,400.,0.,1.2));
    let w=s.pinned_reference_binding.as_mut().unwrap().hlg_display_linear.as_mut().unwrap();w.target_peak_nits=600.;let d=s.delivery(&p).unwrap();let h=kimo_core::color::encode_contract::high(&d,"ffv1_16").unwrap().hlg_reference_display.unwrap();assert!((h.system_gamma-1.1068235251611303).abs()<1e-12);
    s.pinned_reference_binding.as_mut().unwrap().hlg_display_linear.as_mut().unwrap().target_peak_nits=399.;assert!(s.delivery(&p).is_err());
    s.pinned_reference_binding=Some(bind());s.output_transfer=6;assert!(s.delivery(&p).is_err());s.output_transfer=7;
    s.pinned_reference_binding.as_mut().unwrap().pq_display_linear=Some(PqViewBinding{output_space:"DisplayLinearRec2020".into(),display_linear_unit_nits:400.,target_peak_nits:1000.});assert!(s.delivery(&p).unwrap_err().contains("choose exactly one"));
}
#[test]
fn schema21_pinned_hlg_provenance_and_underdeclared_header_refused(){
    let d=Temp::new();let cfg=d.0.join("view.ocio");let text=include_str!("data/pinned_rec2020_display_linear.ocio");std::fs::write(&cfg,text).unwrap();let mut sel=selection();sel.config_path=cfg.to_string_lossy().into_owned();let mut b=bind();b.config_sha256=kimo_core::deps::sha256_hex(text.as_bytes());sel.pinned_reference_binding=Some(b);
    let mut s=Session::new();s.project=managed();s.project.ocio_view_delivery=Some(sel);assert!(view_video::project_uses_pinned_ocio_hlg(&s.project));assert!(!view_video::project_uses_pinned_ocio_pq(&s.project));
    let path=d.0.join("pinned-hlg.kimo");dispatch(&mut s,"save_project",&json!({"path":path})).unwrap();let mut raw:serde_json::Value=serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();assert_eq!(raw["kimo"]["schema_version"],21);
    let mut reopened=Session::new();dispatch(&mut reopened,"load_project",&json!({"path":path})).unwrap();assert!(reopened.project.ocio_view_delivery.as_ref().unwrap().is_pinned_hlg());
    raw["kimo"]["schema_version"]=json!(20);let bad=d.0.join("bad.kimo");std::fs::write(&bad,serde_json::to_vec(&raw).unwrap()).unwrap();assert!(dispatch(&mut reopened,"load_project",&json!({"path":bad})).unwrap_err().contains("requiring schema_version 21"));
    raw["kimo"]["schema_version"]=json!(21);raw["ocio_view_delivery"]["pinned_reference_binding"]["hlg_display_linear"]["target_peak_nits"]=json!(2001.);std::fs::write(&bad,serde_json::to_vec(&raw).unwrap()).unwrap();assert!(dispatch(&mut reopened,"load_project",&json!({"path":bad})).is_err());
    let mut p=managed();p.templates.push(kimo_core::ext::templates::Template{name:"hlg".into(),params:vec![],ops:vec![json!({"tool":"set_pinned_ocio_hlg_view_delivery"})]});assert!(view_video::project_uses_pinned_ocio_hlg(&p));
}
#[test]
fn hlg_and_tempo_reader_features_keep_distinct_order(){
    let d=Temp::new();let mut s=Session::new();
    let p=d.0.join("schema.kimo");
    let schema=|s:&mut Session|->u64{dispatch(s,"save_project",&json!({"path":p})).unwrap();serde_json::from_slice::<serde_json::Value>(&std::fs::read(&p).unwrap()).unwrap()["kimo"]["schema_version"].as_u64().unwrap()};
    assert_eq!(schema(&mut s),2);
    let t=|name:&str,tool:&str|kimo_core::ext::templates::Template{name:name.into(),params:vec![],ops:vec![json!({"tool":tool})]};
    s.project.templates.push(t("sdr","set_pinned_ocio_view_delivery"));assert_eq!(schema(&mut s),18);
    s.project.templates.push(t("pq","set_pinned_ocio_pq_view_delivery"));assert_eq!(schema(&mut s),19);
    s.project.templates.push(t("tempo","inspect_audio_tempo"));assert_eq!(schema(&mut s),20);
    s.project.templates.push(t("hlg","set_pinned_ocio_hlg_view_delivery"));assert_eq!(schema(&mut s),21);
    s.project.templates.pop();assert_eq!(schema(&mut s),20);
    s.project.templates.pop();assert_eq!(schema(&mut s),19);
}
#[cfg(not(feature="native-ocio"))]
#[test]
fn optional_hlg_unavailable_fails_closed(){let mut s=Session::new();s.project=managed();let before=serde_json::to_value(&s.project).unwrap();assert!(dispatch(&mut s,"set_pinned_ocio_hlg_view_delivery",&json!({"selection":selection(),"reference_white_nits":203,"hlg_display_linear":hlg()})).unwrap_err().contains("native-ocio"));assert_eq!(serde_json::to_value(&s.project).unwrap(),before);}
#[cfg(feature="native-ocio")]
#[test]
fn official_hlg_view_requires_linear_identity_destination(){
    use kimo_core::{color::ocio_config,effects::Frame};let d=Temp::new();let cfg=d.0.join("view.ocio");let text=include_str!("data/pinned_rec2020_display_linear.ocio");std::fs::write(&cfg,text).unwrap();let mut sel=selection();sel.config_path=cfg.to_string_lossy().into_owned();let p=managed();
    if ocio_config::version()!=view_video::PINNED_OCIO_VERSION{assert!(sel.pin_hlg(&p,203.,hlg()).is_err());return}
    let s=sel.clone().pin_hlg(&p,203.,hlg()).unwrap();let mut f=Frame{w:1,h:1,d:vec![0.25,0.5,0.75,1.]};s.processor(&p).unwrap().apply(&mut f).unwrap();for (got,want) in f.d[..3].iter().zip([0.325,0.45,0.625]){assert!((*got as f64-want).abs()<2e-6);}
    let wrong=text.replace("encoding: display-linear","encoding: display-linear\n    from_display_reference: !<ExponentTransform> {value: [2,2,2,1]}");std::fs::write(&cfg,wrong).unwrap();assert!(sel.clone().pin_hlg(&p,203.,hlg()).is_err());
    std::fs::write(&cfg,text).unwrap();let mut stale=p.clone();stale.color_pipeline.reference_white=204.;assert!(s.processor(&stale).err().unwrap().contains("reference white stale"));
}
