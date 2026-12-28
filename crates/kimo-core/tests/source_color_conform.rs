use kimo_core::{color::{pipeline::Pipeline,source_contract::{classify,validate_project_route}},commands::{dispatch,Session},model::Project};
use serde_json::{json,Value};
fn stream(primaries:&str,transfer:&str,matrix:&str,range:&str,pix:&str)->Value{
    json!({"codec_type":"video","codec_name":"ffv1","color_primaries":primaries,"color_transfer":transfer,
        "color_space":matrix,"color_range":range,"pix_fmt":pix})
}
#[test]
fn only_exact_tagged_video_signals_map_to_supported_input_math(){
    for (p,t,m,r,pix,g,tf) in [
        ("bt709","bt709","bt709","tv","yuv420p",0,8),
        ("bt709","iec61966-2-1","gbr","pc","gbrp16le",0,1),
        ("bt709","linear","gbr","pc","gbrp16le",0,0),
        ("smpte432","iec61966-2-1","gbr","pc","gbrp16le",2,1),
        ("bt2020","smpte2084","bt2020nc","tv","yuv420p10le",1,6),
        ("bt2020","arib-std-b67","gbr","pc","gbrp16le",1,7),
    ]{
        let s=classify(&stream(p,t,m,r,pix)).unwrap();
        assert_eq!((s.gamut,s.transfer),(g,tf));
    }
    for (p,t,m,r,pix) in [
        ("unknown","bt709","bt709","tv","yuv420p"),
        ("bt709","unknown","bt709","tv","yuv420p"),
        ("bt709","bt709","smpte170m","tv","yuv420p"),
        ("bt709","bt709","bt709","unknown","yuv420p"),
        ("bt709","iec61966-2-1","gbr","tv","gbrp16le"),
        ("bt2020","smpte2084","bt2020nc","tv","yuv420p"),
        ("bt2020","arib-std-b67","bt2020c","tv","yuv420p10le"),
        ("bt709","arib-std-b67","gbr","pc","gbrp16le"),
        ("smpte432","iec61966-2-1","bt709","tv","yuv444p10le"),
        ("bt2020","bt2020-10","bt2020nc","tv","yuv420p10le"),
        ("bt709","log","gbr","pc","gbrp16le"),
        ("bt709","linear","gbr","pc","gbrp10le"),
        ("bt709","bt709","gbr","pc","bayer_rggb16le"),
        ("bt709","bt709","gbr","pc","gray16le"),
    ]{assert!(classify(&stream(p,t,m,r,pix)).is_err(),"{p} {t} {m} {r} {pix}")}
    let mut pq=stream("bt2020","smpte2084","bt2020nc","tv","yuv420p10le");
    pq["bits_per_raw_sample"]=json!("8");assert!(classify(&pq).is_err());
    pq["bits_per_raw_sample"]=json!("12");assert!(classify(&pq).is_err());
    pq["bits_per_raw_sample"]=json!("10");assert!(classify(&pq).is_ok());
    pq["side_data_list"]=json!([{"side_data_type":"DOVI configuration record"}]);assert!(classify(&pq).is_err());
    let mut prores=stream("bt709","bt709","bt709","tv","yuv422p10le");
    prores["codec_name"]=json!("prores");
    assert_eq!(classify(&prores).unwrap().bit_depth,10);
    prores.as_object_mut().unwrap().remove("color_range");
    assert!(classify(&prores).unwrap_err().contains("range"));
    let mut raw=stream("bt709","bt709","gbr","pc","gbrp16le");
    raw["codec_name"]=json!("rawvideo");
    assert!(classify(&raw).is_err());
}
#[test]
fn route_never_guesses_source_reference_or_changes_project(){
    let mut p=Project::default();
    let r=classify(&stream("bt709","bt709","bt709","tv","yuv420p")).unwrap();
    let pq=classify(&stream("bt2020","smpte2084","gbr","pc","gbrp16le")).unwrap();
    let hlg=classify(&stream("bt2020","arib-std-b67","gbr","pc","gbrp16le")).unwrap();
    assert!(validate_project_route(&p,&r,None).is_err());
    p.color_pipeline=Pipeline{enabled:true,linear_resample:true,working_gamut:1,input_gamut:1,input_transfer:0,output_gamut:1,output_transfer:6,reference_white:203.,..Default::default()};
    assert!(validate_project_route(&p,&pq,None).is_err());
    assert!(validate_project_route(&p,&pq,Some(203.)).is_ok());
    assert!(validate_project_route(&p,&hlg,Some(203.)).is_err());
    p.color_pipeline.hlg_input_reference_peak_nits=Some(1000.);
    let before=p.color_pipeline.clone();
    assert!(validate_project_route(&p,&hlg,Some(203.)).is_ok());
    assert!(validate_project_route(&p,&r,None).is_err()); // display master excludes scene BT709 OETF
    assert_eq!(p.color_pipeline,before);
    p.frame_blend_conform=true;assert!(validate_project_route(&p,&hlg,Some(203.)).is_err());
    p.frame_blend_conform=false;p.color_tag_sanity=true;assert!(validate_project_route(&p,&hlg,Some(203.)).is_err());
}
#[test]
fn default_no_history_blocked_and_ambiguous_request(){
    let mut s=Session::new();let before=s.undo.len();
    let blocked=dispatch(&mut s,"conform_input_color",&json!({"clip_ids":["nonexistent"]})).unwrap();
    assert_eq!(blocked["ready"],false);assert_eq!(blocked["no_history"],true);assert_eq!(s.undo.len(),before);
    assert!(dispatch(&mut s,"conform_input_color",&json!({"clip_ids":["a","a"]})).is_err());
    assert!(dispatch(&mut s,"conform_input_color",&json!({"clip_ids":["a"],"dry_run":"false"})).is_err());
    assert!(dispatch(&mut s,"conform_input_color",&json!({"clip_ids":["a"],"dry_run":false})).is_err());
    assert!(dispatch(&mut s,"conform_input_color",&json!({"clip_ids":["a"],"replace_existing":"true"})).is_err());
    assert!(dispatch(&mut s,"conform_input_color",&json!({"clip_ids":["a"],"unexpected":true})).is_err());
}
