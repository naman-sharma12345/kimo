use kimo_core::{color::{pipeline::Pipeline,view_video::{self,Selection,ReferenceBinding}},commands::{Session,dispatch},model::Project};
use serde_json::json;
fn selection()->Selection{
    serde_json::from_value(json!({"config_path":"view.ocio","source":"LinearRec709","display":"Reference monitor",
        "view":"Pinned sRGB example","input_gamut":0,"output_gamut":0,"output_transfer":1})).unwrap()
}
fn managed()->Project{
    let mut p=Project::default();
    p.color_pipeline=Pipeline{enabled:true,linear_resample:true,working_gamut:0,input_gamut:0,input_transfer:0,output_gamut:1,output_transfer:6,
        reference_white:100.,..Default::default()};p
}
fn binding()->ReferenceBinding{
    ReferenceBinding{config_sha256:"9".repeat(64),reference_white_nits:100.,ocio_version:"2.5.2".into(),pq_display_linear:None,hlg_display_linear:None}
}
#[test]
fn legacy_selection_unchanged_and_pinned_shape_checks(){
    let mut p=managed();
    assert!(serde_json::to_value(selection()).unwrap().get("pinned_reference_binding").is_none());
    p.ocio_view_delivery=Some(selection());
    assert!(!view_video::project_uses_pinned_ocio(&p));
    p.ocio_view_delivery.as_mut().unwrap().pinned_reference_binding=Some(binding());
    assert!(view_video::project_uses_pinned_ocio(&p));
    view_video::validate_pinned_ocio_project(&p).unwrap();
    let s=p.ocio_view_delivery.as_ref().unwrap();
    let d=s.delivery(&p).unwrap();assert_eq!((d.output_gamut,d.output_transfer),(0,1));assert_eq!(p.color_pipeline.output_transfer,6);
    p.color_pipeline.reference_white=101.;
    assert!(p.ocio_view_delivery.as_ref().unwrap().delivery(&p).unwrap_err().contains("reference white stale"));
    view_video::validate_pinned_ocio_project(&p).unwrap();
    p.color_pipeline.reference_white=100.;
    p.frame_blend_conform=true;
    assert!(p.ocio_view_delivery.as_ref().unwrap().delivery(&p).unwrap_err().contains("encoded FPS blend"));
    p.frame_blend_conform=false;p.color_pipeline.linear_resample=false;
    assert!(p.ocio_view_delivery.as_ref().unwrap().delivery(&p).is_err());
    p.color_pipeline.linear_resample=true;
    let mut ss=Session::new();ss.project=p.clone();
    let track=dispatch(&mut ss,"add_track",&json!({})).unwrap()["track_id"].clone();
    let clip=dispatch(&mut ss,"add_clip",&json!({"track_id":track,"source_type":"solid","start":0,"duration":1})).unwrap()["clip_id"].as_str().unwrap().to_owned();
    ss.project.find_clip_mut(&clip).unwrap().source=kimo_core::model::Source::Media{asset:"declared".into()};
    ss.project.color_pipeline.input_transfer=6;
    assert!(ss.project.ocio_view_delivery.as_ref().unwrap().delivery(&ss.project).unwrap_err().contains("PQ display-light"));
    p.ocio_view_delivery.as_mut().unwrap().output_transfer=6;
    assert!(view_video::validate_pinned_ocio_project(&p).is_err());
    p.ocio_view_delivery.as_mut().unwrap().output_transfer=1;
    p.ocio_view_delivery.as_mut().unwrap().pinned_reference_binding.as_mut().unwrap().ocio_version="2.5.1".into();
    assert!(view_video::validate_pinned_ocio_project(&p).is_err());
}
#[test]
fn template_detection_and_clear_grammar(){
    use kimo_core::ext::templates::Template;
    let mut p=managed();
    p.templates.push(Template{name:"pinned".into(),params:vec![],ops:vec![json!({"tool":"set_pinned_ocio_view_delivery"})]});
    assert!(view_video::project_uses_pinned_ocio(&p));
    view_video::validate_pinned_ocio_project(&p).unwrap();
    let mut s=Session::new();
    assert!(dispatch(&mut s,"set_pinned_ocio_view_delivery",&json!({"clear":"true"})).is_err());
    assert!(dispatch(&mut s,"set_pinned_ocio_view_delivery",&json!({"clear":true,"selection":{}})).is_err());
    assert!(dispatch(&mut s,"set_pinned_ocio_view_delivery",&json!({"clear":true,"typo":false})).is_err());
    s.project.ocio_view_delivery=Some(selection());
    assert!(dispatch(&mut s,"set_pinned_ocio_view_delivery",&json!({"clear":true})).is_err());
    s.project.ocio_view_delivery.as_mut().unwrap().pinned_reference_binding=Some(binding());
    dispatch(&mut s,"set_pinned_ocio_view_delivery",&json!({"clear":true})).unwrap();
    assert!(s.project.ocio_view_delivery.is_none());
}

#[test]
fn persisted_pin_requires_new_reader_without_optional_native_dependency(){
    use std::{path::PathBuf,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Dir(PathBuf);
    impl Drop for Dir{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    let tmp=Dir(std::env::temp_dir().join(format!("kimo-pinned-schema-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed))));
    std::fs::create_dir(&tmp.0).unwrap();
    let config=tmp.0.join("view.ocio");
    let text=include_str!("data/pinned_rec709.ocio");
    std::fs::write(&config,text).unwrap();
    let mut ss=Session::new();ss.project=managed();
    let path=tmp.0.join("ordinary.kimo");
    dispatch(&mut ss,"save_project",&json!({"path":path})).unwrap();
    let ordinary:serde_json::Value=serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(ordinary["kimo"]["schema_version"],2);
    let mut sel=selection();sel.config_path=config.to_string_lossy().into_owned();
    let mut pin=binding();pin.config_sha256=kimo_core::deps::sha256_hex(text.as_bytes());
    sel.pinned_reference_binding=Some(pin);ss.project.ocio_view_delivery=Some(sel);
    let path=tmp.0.join("pinned.kimo");
    dispatch(&mut ss,"save_project",&json!({"path":path})).unwrap();
    let mut raw:serde_json::Value=serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw["kimo"]["schema_version"],18);
    let mut reopened=Session::new();
    dispatch(&mut reopened,"load_project",&json!({"path":path})).unwrap();
    assert!(reopened.project.ocio_view_delivery.as_ref().unwrap().is_pinned());
    raw["kimo"]["schema_version"]=json!(17);
    let wrong=tmp.0.join("underdeclared.kimo");
    std::fs::write(&wrong,serde_json::to_vec(&raw).unwrap()).unwrap();
    assert!(dispatch(&mut reopened,"load_project",&json!({"path":wrong})).unwrap_err().contains("requiring schema_version 18"));
    // A malformed pin cannot enter a valid project even with the new header.
    raw["kimo"]["schema_version"]=json!(18);
    raw["ocio_view_delivery"]["pinned_reference_binding"]["config_sha256"]=json!("bad");
    std::fs::write(&wrong,serde_json::to_vec(&raw).unwrap()).unwrap();
    assert!(dispatch(&mut reopened,"load_project",&json!({"path":wrong})).is_err());
}

#[cfg(not(feature="native-ocio"))]
#[test]
fn optional_dependency_default_fails_closed(){
    let mut s=Session::new();s.project=managed();
    assert!(dispatch(&mut s,"set_pinned_ocio_view_delivery",&json!({"selection":selection(),"reference_white_nits":100})).unwrap_err().contains("native-ocio"));
    let mut selection=selection();selection.pinned_reference_binding=Some(binding());
    s.project.ocio_view_delivery=Some(selection);
    let inspect=dispatch(&mut s,"inspect_pinned_ocio_view_delivery",&json!({})).unwrap();
    assert_eq!(inspect["ready"],false);
    assert!(dispatch(&mut s,"render_pinned_ocio_view_still",&json!({})).unwrap_err().contains("native-ocio"));
    assert!(dispatch(&mut s,"export_ocio_view_video",&json!({})).unwrap_err().contains("native-ocio"));
}
#[cfg(feature="native-ocio")]
#[test]
fn actual_patched_processor_pin_and_strict_config(){
    use kimo_core::{color::ocio_config,effects::Frame};
    use std::{path::PathBuf,sync::atomic::{AtomicU64,Ordering}};
    if ocio_config::version()!=view_video::PINNED_OCIO_VERSION {
        // Existing optional 2.5.1 users keep old tests: the new route must reject it.
        let mut s=Session::new();s.project=managed();
        assert!(dispatch(&mut s,"set_pinned_ocio_view_delivery",&json!({"selection":selection(),"reference_white_nits":100})).is_err());return
    }
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Dir(PathBuf);impl Drop for Dir{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    let tmp=Dir(std::env::temp_dir().join(format!("kimo-pinned-view-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed))));
    std::fs::create_dir(&tmp.0).unwrap();
    let path=tmp.0.join("view.ocio");
    let text=include_str!("data/pinned_rec709.ocio");
    std::fs::write(&path,text).unwrap();
    let p=managed();
    let mut s=selection();s.config_path=path.to_string_lossy().into_owned();
    let pinned=s.clone().pin(&p,100.).unwrap();
    assert_eq!(pinned.pinned_reference_binding.as_ref().unwrap().config_sha256,kimo_core::deps::sha256_hex(text.as_bytes()));
    let mut f=Frame{w:2,h:1,d:vec![0.18,0.45,0.8,0.3,0.,0.001,0.5,0.]};
    let before=f.d.clone();
    pinned.processor(&p).unwrap().apply(&mut f).unwrap();
    fn srgb(v:f64)->f64{if v<=0.0031308{12.92*v}else{1.055*v.powf(1./2.4)-0.055}}
    for (a,b) in f.d.chunks_exact(4).zip(before.chunks_exact(4)){
        for (i,gain) in [0.5,0.8,0.25].iter().enumerate(){let oracle=srgb(b[i] as f64*gain);assert!((a[i] as f64-oracle).abs()<0.0001,"{} {oracle}",a[i]);}
        assert_eq!(a[3].to_bits(),b[3].to_bits());
    }
    // Same-byte-count change must still invalidate; no file stat shortcut.
    let changed=text.replace("matrix: [0.5,","matrix: [0.6,");assert_eq!(text.len(),changed.len());
    std::fs::write(&path,&changed).unwrap();
    assert!(pinned.processor(&p).err().unwrap().contains("config bytes changed"));
    // Strictly no external LUT regardless of where it is nested.
    let file=text.replace("!<ExponentWithLinearTransform> {gamma: [2.4,2.4,2.4,1], offset: [0.055,0.055,0.055,0], direction: inverse}","!<GroupTransform> {children: [!<FileTransform> {src: forbidden.cube}]}");
    assert_ne!(text,file);std::fs::write(&path,&file).unwrap();
    assert!(s.clone().pin(&p,100.).is_err());
    let env=text.replace("environment: {}","environment: {SHOT: A}");
    std::fs::write(&path,&env).unwrap();assert!(s.clone().pin(&p,100.).is_err());
    let context=text.replace("name: LinearRec709","name: \"$SHOT\"");
    std::fs::write(&path,&context).unwrap();assert!(s.clone().pin(&p,100.).is_err());
    std::fs::write(&path,text).unwrap();
    let mut alias=s.clone();alias.source="scene_linear".into();
    assert!(alias.pin(&p,100.).unwrap_err().contains("exact listed non-data"));
    assert!(s.pin(&p,101.).is_err());
}
