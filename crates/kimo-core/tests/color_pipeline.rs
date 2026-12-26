use kimo_core::{color::pipeline::{Pipeline,rgba16},effects::Frame,commands::{Session,dispatch},model::Project};use serde_json::json;
#[test]fn old_project_default(){let mut v=serde_json::to_value(Project::default()).unwrap();v.as_object_mut().unwrap().remove("color_pipeline");let p:Project=serde_json::from_value(v).unwrap();assert!(!p.color_pipeline.enabled)}
#[test]fn pipeline_settings_invalid(){for p in [Pipeline{enabled:true,working_gamut:99,..Default::default()},Pipeline{reference_white:0.,..Default::default()},Pipeline{input_transfer:99,..Default::default()}]{assert!(p.validate().is_err())}}
#[test]fn rgba16_keeps_precision(){let f=Frame{w:1024,h:1,d:(0..1024).flat_map(|i|[i as f32/1023.,0.,0.,1.]).collect()};let b=rgba16(&f).unwrap();let vals:std::collections::HashSet<_>=b.chunks_exact(8).map(|v|u16::from_le_bytes([v[0],v[1]])).collect();assert_eq!(vals.len(),1024);assert!(rgba16(&Frame{w:1,h:1,d:vec![f32::NAN;4]}).is_err())}
#[test]fn working_composite_linear(){let mut s=Session::new();dispatch(&mut s,"project_set",&json!({"width":16,"height":16,"fps":25})).unwrap();dispatch(&mut s,"set_color_pipeline",&json!({"settings":{"enabled":true,"working_gamut":0}})).unwrap();for color in [[0.,0.,0.],[1.,1.,1.]]{let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].as_str().unwrap().to_string();let c=dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"solid","color":color,"start":0,"duration":1})).unwrap()["clip_id"].as_str().unwrap().to_string();if color[0]>0.{dispatch(&mut s,"set_property",&json!({"clip_id":c,"property":"opacity","value":0.5})).unwrap();}}let mut f=kimo_core::render::render_frame(&s.project,0.,&s.cache).unwrap();assert!((f.d[0]-0.5).abs()<1e-6);kimo_core::color::pipeline::output(&s.project,&mut f).unwrap();assert!((f.d[0]-0.7353569).abs()<1e-6)}
#[test]fn integer_linear_fit_optin(){use std::io::Write;use std::process::{Command,Stdio};let path=std::env::temp_dir().join(format!("kimo-int-fit-{}.png",std::process::id()));let mut ch=Command::new("ffmpeg").args(["-v","error","-y","-f","rawvideo","-pix_fmt","rgba64le","-s","32x16","-i","-","-frames:v","1",path.to_str().unwrap()]).stdin(Stdio::piped()).spawn().unwrap();let bytes:Vec<u8>=(0..512).flat_map(|i|{let v=if i%2==0{0u16}else{65535};[v,v,v,65535].into_iter().flat_map(u16::to_le_bytes)}).collect();ch.stdin.take().unwrap().write_all(&bytes).unwrap();assert!(ch.wait().unwrap().success());let mut s=Session::new();dispatch(&mut s,"project_set",&json!({"width":16,"height":16,"fps":25})).unwrap();let a=dispatch(&mut s,"import_media",&json!({"path":path})).unwrap()["asset_id"].clone();let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();let c=dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"media","asset_id":a,"start":0,"duration":1,"fit":"stretch"})).unwrap()["clip_id"].clone();dispatch(&mut s,"set_color_pipeline",&json!({"settings":{"enabled":true,"linear_resample":true,"input_transfer":1,"working_gamut":0}})).unwrap();kimo_core::render::prepare_at(&s.project,&mut s.cache,Some(0.)).unwrap();assert!(s.cache.frames_of(c.as_str().unwrap()).unwrap().working_linear);let f=kimo_core::render::render_frame(&s.project,0.,&s.cache).unwrap();assert!(f.d.chunks_exact(4).all(|px|(px[0]-0.5).abs()<1e-6));dispatch(&mut s,"set_color_pipeline",&json!({"settings":{"enabled":true,"working_gamut":0}})).unwrap();assert!(!s.project.color_pipeline.linear_resample);std::fs::remove_file(path).unwrap();}
#[test]fn integer_table_matches_general_transform(){use kimo_core::{color::pipeline::{Input16,input},model::Source};let mut s=Session::new();let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();let id=dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"solid","start":0,"duration":1})).unwrap()["clip_id"].as_str().unwrap().to_string();let mut c=s.project.find_clip(&id).unwrap().clone();c.source=Source::Media{asset:"test".into()};let bytes:Vec<u8>=(0..65536u32).flat_map(|i|[i as u16,(65535-i) as u16,(i.wrapping_mul(17)%65536) as u16,32768].into_iter().flat_map(u16::to_le_bytes)).collect();for t in 0..9{for g in [0,3,5,7]{s.project.color_pipeline=Pipeline{enabled:true,input_transfer:t,input_gamut:g,working_gamut:3,reference_white:123.456,..Default::default()};let mut f=Frame{w:65536,h:1,d:bytes.chunks_exact(2).map(|b|u16::from_le_bytes([b[0],b[1]]) as f32/65535.).collect()};input(&s.project,&c,&mut f).unwrap();let d=Input16::new(&s.project,&c).unwrap().decode(&bytes).unwrap();assert_eq!(d,f.d,"transfer{t} gamut{g}");}}}
#[test]fn hostile_rgba16_shape(){for f in [Frame{w:0,h:1,d:vec![]},Frame{w:2,h:1,d:vec![0.;4]},Frame{w:usize::MAX,h:2,d:vec![]}]{assert!(rgba16(&f).is_err());}}
#[test]fn high_export_invalid_preflight(){use kimo_core::color::pipeline::export_high;let mut p=Project::default();for (path,format,crf) in [("/tmp/x.mkv","ffv1_16",52),("/tmp/x.mov","garbage",18),("/tmp/x.mp4","ffv1_16",18)]{assert!(export_high(&p,path,format,crf).is_err());}p.width=1;assert!(export_high(&p,"/tmp/x.mp4","hevc10",18).is_err());p.width=2;p.fps=f64::INFINITY;assert!(export_high(&p,"/tmp/x.mkv","ffv1_16",18).is_err());p.fps=25.;assert!(export_high(&p,"/tmp/x.mkv","ffv1_16",18).is_err());}
#[test]fn high_export_short_fixture(){use kimo_core::color::pipeline::export_high;let mut s=Session::new();dispatch(&mut s,"project_set",&json!({"width":16,"height":16,"fps":25})).unwrap();let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"solid","start":0,"duration":0.1})).unwrap();let path=std::env::temp_dir().join(format!("kimo-guard-export-{}.mkv",std::process::id()));assert!(export_high(&s.project,path.to_str().unwrap(),"ffv1_16",18).is_ok());std::fs::remove_file(path).unwrap();}
#[test]fn rec709_integer16_tags_and_lossless_values(){use kimo_core::color::pipeline::export_high;use std::process::Command;let mut s=Session::new();dispatch(&mut s,"project_set",&json!({"width":16,"height":16,"fps":25})).unwrap();let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"solid","color":[0.8,0.3,0.1],"start":0,"duration":0.1})).unwrap();dispatch(&mut s,"set_color_pipeline",&json!({"settings":{"enabled":true,"output_gamut":0,"output_transfer":1}})).unwrap();let path=std::env::temp_dir().join(format!("kimo-sdr-tags-{}.mkv",std::process::id()));export_high(&s.project,path.to_str().unwrap(),"ffv1_16",18).unwrap();let probe=Command::new("ffprobe").args(["-v","error","-show_entries","stream=color_space,color_transfer,color_primaries,color_range","-of","json",path.to_str().unwrap()]).output().unwrap();let v:serde_json::Value=serde_json::from_slice(&probe.stdout).unwrap();assert_eq!(v["streams"][0]["color_primaries"],"bt709");assert_eq!(v["streams"][0]["color_transfer"],"iec61966-2-1");assert_eq!(v["streams"][0]["color_space"],"gbr");let bytes=Command::new("ffmpeg").args(["-v","error","-i",path.to_str().unwrap(),"-frames:v","1","-f","rawvideo","-pix_fmt","rgba64le","-"]).output().unwrap().stdout;for (j,c) in [0.8,0.3,0.1].iter().enumerate(){let got=u16::from_le_bytes([bytes[j*2],bytes[j*2+1]]) as f64/65535.;assert!((got-c).abs()<0.00002);}std::fs::remove_file(path).unwrap();}
#[test]fn hdr_rgb16_tags_and_decode_match(){use kimo_core::color::pipeline::{export_high,output};use std::process::Command;let mut s=Session::new();dispatch(&mut s,"project_set",&json!({"width":16,"height":16,"fps":25})).unwrap();let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"solid","color":[0.8,0.3,0.1],"start":0,"duration":0.1})).unwrap();for (transfer,tag) in [(6,"smpte2084"),(7,"arib-std-b67")]{dispatch(&mut s,"set_color_pipeline",&json!({"settings":{"enabled":true,"output_gamut":1,"output_transfer":transfer,"reference_white":203}})).unwrap();let mut f=kimo_core::render::render_frame(&s.project,0.,&s.cache).unwrap();output(&s.project,&mut f).unwrap();let path=std::env::temp_dir().join(format!("kimo-hdr-rgb-{}-{transfer}.mkv",std::process::id()));export_high(&s.project,path.to_str().unwrap(),"ffv1_16",18).unwrap();let probe=Command::new("ffprobe").args(["-v","error","-show_entries","stream=color_space,color_transfer,color_primaries","-of","json",path.to_str().unwrap()]).output().unwrap();let v:serde_json::Value=serde_json::from_slice(&probe.stdout).unwrap();assert_eq!(v["streams"][0]["color_primaries"],"bt2020");assert_eq!(v["streams"][0]["color_transfer"],tag);assert_eq!(v["streams"][0]["color_space"],"gbr");let bytes=Command::new("ffmpeg").args(["-v","error","-i",path.to_str().unwrap(),"-frames:v","1","-f","rawvideo","-pix_fmt","rgba64le","-"]).output().unwrap().stdout;for j in 0..3{let got=u16::from_le_bytes([bytes[j*2],bytes[j*2+1]]) as f64/65535.;assert!((got-f.d[j] as f64).abs()<0.000016);}std::fs::remove_file(path).unwrap();}}
#[test]fn inspect_declared_contracts(){use kimo_core::color::pipeline::inspect;let mut s=Session::new();assert_eq!(inspect(&s.project).unwrap()["render_domain"],"legacy_display_referred");dispatch(&mut s,"set_color_pipeline",&json!({"settings":{"enabled":true,"working_gamut":3}})).unwrap();let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();let c=dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"solid","start":0,"duration":1})).unwrap()["clip_id"].clone();dispatch(&mut s,"add_managed_linear_effect",&json!({"clip_id":c,"kind":"linear_grade"})).unwrap();let v=inspect(&s.project).unwrap();assert_eq!(v["effect_contracts"][0]["stale_project_contract"],false);assert_eq!(v["reference_tool"]["dependency_availability"],"not checked");s.project.color_pipeline.working_gamut=0;assert_eq!(inspect(&s.project).unwrap()["effect_contracts"][0]["stale_project_contract"],true);s.project.color_pipeline.working_gamut=99;assert!(inspect(&s.project).is_err());}
#[test]fn inspect_media_input_overrides(){use kimo_core::{model::Source,color::pipeline::inspect,keyframe::Prop};let mut s=Session::new();let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();let c=dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"solid","start":0,"duration":1})).unwrap()["clip_id"].as_str().unwrap().to_string();let clip=s.project.find_clip_mut(&c).unwrap();clip.source=Source::Media{asset:"source".into()};clip.props.insert("input_gamut".into(),Prop::new(5.));clip.props.insert("input_transfer".into(),Prop::new(4.));let v=inspect(&s.project).unwrap();assert_eq!(v["media_input_contracts"][0]["input_gamut_id"],5.);assert_eq!(v["media_input_contracts"][0]["input_transfer_id"],4.);s.project.find_clip_mut(&c).unwrap().props.insert("input_transfer".into(),Prop::new(99.));assert_eq!(inspect(&s.project).unwrap()["media_input_contracts"][0]["valid_ids"],false);}
#[test]fn animated_input_encoding_rejected(){use kimo_core::{model::Source,color::pipeline::{input,Input16},keyframe::Prop};let mut s=Session::new();s.project.color_pipeline.enabled=true;let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();let id=dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"solid","start":0,"duration":1})).unwrap()["clip_id"].as_str().unwrap().to_string();let mut c=s.project.find_clip(&id).unwrap().clone();c.source=Source::Media{asset:"source".into()};let mut v=Prop::new(1.);v.keys=serde_json::from_value(json!([{"t":0,"v":1,"ease":"linear"}])).unwrap();c.props.insert("input_transfer".into(),v);let mut f=Frame{w:1,h:1,d:vec![0.2;4]};assert!(input(&s.project,&c,&mut f).is_err());assert!(Input16::new(&s.project,&c).is_err());}

#[test]fn rgba16_requires_valid_alpha_and_clamps_rgb(){use kimo_core::{color::pipeline,effects::Frame};for alpha in [-0.1,1.01,f32::NAN,f32::INFINITY]{let f=Frame{w:1,h:1,d:vec![0.1,0.2,0.3,alpha]};assert!(pipeline::rgba16(&f).is_err());}let f=Frame{w:1,h:1,d:vec![-0.25,4.,0.5,0.25]};let b=pipeline::rgba16(&f).unwrap();let q:Vec<_>=b.chunks_exact(2).map(|v|u16::from_le_bytes([v[0],v[1]])).collect();assert_eq!(q,vec![0,65535,32768,16384]);}


#[test]
fn hlg_reference_display_inverse_and_nominal_domain() {
    use kimo_core::color::{hdr_validation::HlgTarget,managed};
    // Independent BT.2100-3 Table 5 reference expressions.
    let a=0.17883277_f64;let b=1.-4.*a;let c=0.5-a*(4.*a).ln();
    let decode=|v:f64|if v<=0.5{v*v/3.}else{(((v-c)/a).exp()+b)/12.};
    for peak in [400.,1000.,2000.] {
        let target=HlgTarget::new(peak).unwrap();
        let gamma=1.2+0.42*(peak/1000_f64).log10();
        for r in [0.,0.02,0.18,0.5,1.] {
            for g in [0.,0.07,0.3,0.8,1.] {
                for blue in [0.,0.11,0.6,1.] {
                    let scene=[r,g,blue];let luma:f64=0.2627*r+0.6780*g+0.0593*blue;
                    let display=scene.map(|x|if luma==0.{0.}else{peak*luma.powf(gamma-1.)*x});
                    let inv=target.inverse_ootf(display).unwrap();
                    for j in 0..3 {assert!((inv[j]-scene[j]).abs()<1e-12);}
                    let mut frame=Frame{w:1,h:1,d:vec![(display[0]/203.) as f32,(display[1]/203.) as f32,(display[2]/203.) as f32,0.375]};
                    target.encode_display_frame(&mut frame,1,203.).unwrap();
                    assert_eq!(frame.d[3],0.375);
                    let s=[decode(frame.d[0] as f64),decode(frame.d[1] as f64),decode(frame.d[2] as f64)];
                    let y=0.2627*s[0]+0.6780*s[1]+0.0593*s[2];
                    for j in 0..3 {
                        let got=if y==0.{0.}else{peak*y.powf(gamma-1.)*s[j]};
                        assert!((got-display[j]).abs()<0.002,"peak={peak} scene={scene:?}; got={got} expected={}",display[j]);
                    }
                }
            }
        }
    }
    let target=HlgTarget::new(1000.).unwrap();
    let mut white=Frame{w:1,h:1,d:vec![1.,1.,1.,1.]};
    target.encode_display_frame(&mut white,1,203.).unwrap();
    assert!((white.d[0]-0.74987736).abs()<2e-7);
    assert!((white.d[0] as f64-managed::encode(7,1.,203.)).abs()>0.24);
    let color=[203.,101.5,50.75];let inv=target.inverse_ootf(color).unwrap();
    let naive=color.map(|v|(v/1000_f64).powf(1./1.2));
    assert!(inv.into_iter().zip(naive).any(|(a,b)|(a-b).abs()>0.02));
    assert!(target.inverse_ootf([1000.,0.,0.]).is_err(),"saturated display pixel can exceed nominal HLG scene capacity");
    assert!(target.inverse_ootf([-0.1,0.,0.]).is_err());
    assert!(target.inverse_ootf([1001.,1001.,1001.]).is_err());
    let mut bad=Frame{w:2,h:1,d:vec![0.25,0.25,0.25,1.,5.,0.,0.,1.]};let original=bad.d.clone();
    assert!(target.encode_display_frame(&mut bad,1,203.).is_err());
    assert_eq!(bad.d,original,"preflight preserves whole frame on invalid later pixel");
}

#[test]
fn hlg_reference_pipeline_contract_and_legacy_unchanged() {
    use kimo_core::color::{pipeline,encode_contract};
    let mut p=Project::default();
    p.color_pipeline=Pipeline{enabled:true,working_gamut:1,input_gamut:1,input_transfer:0,output_gamut:1,output_transfer:7,reference_white:203.,..Default::default()};
    let original=serde_json::to_value(&p.color_pipeline).unwrap();
    assert!(original.get("hlg_reference_peak_nits").is_none());
    let mut legacy=Frame{w:1,h:1,d:vec![1.,1.,1.,1.]};
    pipeline::output(&p,&mut legacy).unwrap();assert!((legacy.d[0]-1.).abs()<1e-6);
    assert!(serde_json::to_value(encode_contract::high(&p.color_pipeline,"hevc10").unwrap()).unwrap().get("hlg_reference_display").is_none());
    p.color_pipeline.hlg_reference_peak_nits=Some(1000.);
    let q=serde_json::from_value::<Pipeline>(serde_json::to_value(&p.color_pipeline).unwrap()).unwrap();
    assert_eq!(q.hlg_reference_peak_nits,Some(1000.));
    let mut f=Frame{w:1,h:1,d:vec![1.,1.,1.,1.]};
    pipeline::output(&p,&mut f).unwrap();assert!((f.d[0]-0.74987736).abs()<2e-7);
    let contract=serde_json::to_value(encode_contract::high(&q,"hevc10").unwrap()).unwrap();
    assert_eq!(contract["transfer_tag"],"arib-std-b67");
    assert_eq!(contract["matrix"],"bt2020nc");
    assert_eq!(contract["hlg_reference_display"]["system_gamma"],1.2);
    assert_eq!(contract["hlg_reference_display"]["reference_white_nits"],203.);
    for q in [Pipeline{hlg_reference_peak_nits:Some(399.),..q.clone()},Pipeline{output_transfer:6,..q.clone()},Pipeline{output_gamut:0,..q.clone()},Pipeline{tone_map:true,..q.clone()},Pipeline{gamut_compress:true,..q.clone()},Pipeline{reference_white:1001.,..q.clone()},Pipeline{input_transfer:7,..q.clone()},Pipeline{input_transfer:4,..q.clone()}] {
        assert!(q.validate().is_err(),"{q:?}");
    }
    p.hdr_tonemap=true;assert!(pipeline::output(&p,&mut f).is_err());
}

#[test]
fn hlg_reference_profile_rejects_scene_input_overrides_and_routes() {
    let mut s=Session::new();
    let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
    let c=dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"solid","color":[1,1,1],"start":0,"duration":1})).unwrap()["clip_id"].as_str().unwrap().to_string();
    s.project.find_clip_mut(&c).unwrap().source=kimo_core::model::Source::Media{asset:"unused".into()};
    let settings=json!({"enabled":true,"working_gamut":1,"input_gamut":1,"input_transfer":6,"output_gamut":1,"output_transfer":7,"reference_white":203,"hlg_reference_peak_nits":1000});
    dispatch(&mut s,"set_color_pipeline",&json!({"settings":settings})).unwrap();
    assert!(dispatch(&mut s,"set_clip_input_color",&json!({"clip_id":c,"gamut":1,"transfer":7})).is_err());
    dispatch(&mut s,"set_clip_input_color",&json!({"clip_id":c,"gamut":1,"transfer":6})).unwrap();
    let snapshot=s.project.color_pipeline.clone();
    s.project.hdr_tonemap=true;
    assert!(dispatch(&mut s,"set_color_pipeline",&json!({"settings":settings})).is_err());
    assert_eq!(s.project.color_pipeline,snapshot);
    s.project.hdr_tonemap=false;
    s.project.find_clip_mut(&c).unwrap().props.insert("input_transfer".into(),kimo_core::keyframe::Prop::new(7.));
    assert!(dispatch(&mut s,"set_color_pipeline",&json!({"settings":settings})).is_err());
    assert_eq!(s.project.color_pipeline,snapshot);
    let mut f=Frame{w:1,h:1,d:vec![0.5,0.5,0.5,1.]};
    let clip=s.project.find_clip(&c).unwrap();
    assert!(kimo_core::color::pipeline::Input16::new(&s.project,clip).is_err());
    assert!(kimo_core::color::pipeline::input(&s.project,clip,&mut f).is_err());
}
