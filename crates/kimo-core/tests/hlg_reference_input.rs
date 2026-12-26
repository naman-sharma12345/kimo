use kimo_core::{
    color::{hdr_validation::{HlgTarget,encode_reference_pq_frame},pipeline::{self,Input16,Pipeline},managed,encode_contract},
    effects::Frame, model::{Project,Source}, commands::{Session,dispatch},
};
use serde_json::json;

// Independent rational PQ constants and computed HLG b/c (BT.2100-3).
fn hlg_inverse(v:f64)->f64 {
    let a:f64=0.17883277;
    let b=1.-4.*a;
    let c=0.5-a*(4.*a).ln();
    if v<=0.5 { v*v/3. } else { (((v-c)/a).exp()+b)/12. }
}
fn display(code:[f32;3],peak:f64)->[f64;3]{
    let s=code.map(|v|hlg_inverse(v as f64));
    let y=0.2627*s[0]+0.6780*s[1]+0.0593*s[2];
    if y==0. {return [0.;3]}
    let gamma=1.2+0.42*(peak/1000.).log10();
    s.map(|v|peak*y.powf(gamma-1.)*v)
}
fn pq(nits:f64)->f64{
    let l=(nits/10000.).powf(2610./16384.);
    ((3424./4096.+2413./128.*l)/(1.+2392./128.*l)).powf(2523./32.)
}
fn settings(peak:f64)->Pipeline{
    Pipeline{enabled:true,linear_resample:true,working_gamut:1,input_gamut:1,input_transfer:7,
        output_gamut:1,output_transfer:6,reference_white:203.,
        hlg_input_reference_peak_nits:Some(peak),..Default::default()}
}
fn clip(s:&mut Session)->String{
    let tr=dispatch(s,"add_track",&json!({})).unwrap()["track_id"].clone();
    let id=dispatch(s,"add_clip",&json!({"track_id":tr,"source_type":"solid","start":0,"duration":1})).unwrap()["clip_id"].as_str().unwrap().to_string();
    s.project.find_clip_mut(&id).unwrap().source=Source::Media{asset:"test".into()};
    id
}
#[test]
fn input_reference_oracle_and_exact_integer_table(){
    let mut s=Session::new();
    let id=clip(&mut s);
    let c=s.project.find_clip(&id).unwrap().clone();
    let bytes:Vec<u8>=(0..65536u32).flat_map(|i|[i as u16,(65535-i) as u16,(i.wrapping_mul(17)%65536) as u16,32768].into_iter().flat_map(u16::to_le_bytes)).collect();
    let values:Vec<f32>=bytes.chunks_exact(2).map(|v|u16::from_le_bytes([v[0],v[1]]) as f32/65535.).collect();
    let mut max_nits:f64=0.;
    let mut max_pq:f64=0.;
    for peak in [400.,600.,1000.,2000.] {
        for gamut in [1,3] {
            s.project.color_pipeline=Pipeline{working_gamut:gamut,..settings(peak)};
            let mut f=Frame{w:65536,h:1,d:values.clone()};
            pipeline::input(&s.project,&c,&mut f).unwrap();
            assert_eq!(Input16::new(&s.project,&c).unwrap().decode(&bytes).unwrap(),f.d);
            let matrix=managed::conversion(1,gamut);
            let mut reference=Vec::with_capacity(f.d.len());
            for (input,actual) in values.chunks_exact(4).zip(f.d.chunks_exact(4)){
                let expected=display([input[0],input[1],input[2]],peak);
                let converted=managed::mv(matrix,expected);
                for i in 0..3 {
                    max_nits=max_nits.max((actual[i] as f64*203.-converted[i]).abs());
                }
                assert_eq!(input[3].to_bits(),actual[3].to_bits());
                reference.push(expected);
            }
            pipeline::output(&s.project,&mut f).unwrap();
            for (expected,actual) in reference.iter().zip(f.d.chunks_exact(4)){
                for i in 0..3{max_pq=max_pq.max((actual[i] as f64-pq(expected[i])).abs())}
            }
        }
    }
    println!("HLG source OOTF max reference nits error {max_nits:.8e}, PQ code {max_pq:.8e}");
    assert!(max_nits<0.0005,"{max_nits}");
    // Gamut roundtrip F32 can amplify tiny black-component differences in PQ.
    assert!(max_pq<0.002,"{max_pq}");
}
#[test]
fn nominal_hlg_and_pq_frames_are_atomic_with_alpha_untouched(){
    let t=HlgTarget::new(1000.).unwrap();
    for bad in [-0.001,1.0001,f64::NAN] {assert!(HlgTarget::decode_scene_signal(bad).is_err());}
    let mut f=Frame{w:2,h:1,d:vec![0.75,0.5,0.25,0.23,1.01,0.5,0.2,1.]};
    let original=f.d.clone();
    assert!(t.decode_signal_frame(&mut f,1,203.).is_err());
    assert_eq!(f.d,original);
    f.d[4]=1.;
    t.decode_signal_frame(&mut f,1,203.).unwrap();
    assert_eq!(f.d[3].to_bits(),original[3].to_bits());
    let expected=display([0.75,0.5,0.25],1000.);
    for i in 0..3 {assert!((f.d[i] as f64*203.-expected[i]).abs()<0.0001);}
    t.encode_display_frame(&mut f,1,203.).unwrap();
    for i in 0..3{assert!((f.d[i]-original[i]).abs()<1e-7)}
    for bad in [-0.001,50.] {
        let mut f=Frame{w:2,h:1,d:vec![1.,0.7,0.4,0.2,bad,1.,1.,1.]};
        let original=f.d.clone();
        assert!(encode_reference_pq_frame(&mut f,1,203.).is_err());
        assert_eq!(f.d,original);
    }
}
#[test]
fn explicit_source_declaration_and_legacy_serialization(){
    let q=settings(1000.);
    q.validate().unwrap();
    let mut p=Project::default();assert!(!pipeline::project_uses_hlg_reference_input(&p));
    assert!(serde_json::to_value(&p.color_pipeline).unwrap().get("hlg_input_reference_peak_nits").is_none());
    p.color_pipeline=q.clone();
    assert!(pipeline::project_uses_hlg_reference_input(&p));
    pipeline::validate_hlg_reference_input_project(&p).unwrap();
    let contract=serde_json::to_value(encode_contract::high(&q,"ffv1_16").unwrap()).unwrap();
    assert_eq!(contract["transfer_tag"],"smpte2084");
    assert_eq!(contract["hlg_input_reference_display"]["peak_nits"],1000.);
    assert_eq!(contract["hlg_input_reference_display"]["reference_white_nits"],203.);
    assert!(contract.get("hlg_reference_display").is_none());
    for bad in [
        Pipeline{enabled:false,..q.clone()},Pipeline{linear_resample:false,..q.clone()},
        Pipeline{input_gamut:0,..q.clone()},Pipeline{input_transfer:4,..q.clone()},
        Pipeline{output_gamut:0,..q.clone()},Pipeline{output_transfer:1,..q.clone()},
        Pipeline{output_transfer:7,..q.clone()},Pipeline{reference_white:1100.,..q.clone()},
        Pipeline{hlg_input_reference_peak_nits:Some(399.),..q.clone()},
        Pipeline{tone_map:true,..q.clone()},Pipeline{gamut_compress:true,..q.clone()}
    ]{assert!(bad.validate().is_err(),"{bad:?}");}
    p.hdr_tonemap=true;assert!(pipeline::validate_hlg_reference_input_project(&p).is_err());
    p.hdr_tonemap=false;p.color_tag_sanity=true;assert!(pipeline::validate_hlg_reference_input_project(&p).is_err());
    p.color_tag_sanity=false;p.frame_blend_conform=true;assert!(pipeline::validate_hlg_reference_input_project(&p).is_err());
    p.frame_blend_conform=false;
    let hlg=Pipeline{output_transfer:7,hlg_reference_peak_nits:Some(1000.),..q.clone()};
    hlg.validate().unwrap();
    let mut s=Session::new();let id=clip(&mut s);s.project.color_pipeline=q;
    assert!(dispatch(&mut s,"set_clip_input_color",&json!({"clip_id":id,"gamut":0,"transfer":7})).is_err());
    assert!(dispatch(&mut s,"set_clip_input_color",&json!({"clip_id":id,"gamut":1,"transfer":7})).is_ok());
}

#[test]
fn template_literal_and_default_require_new_reader_only_when_declared() {
    use kimo_core::ext::templates::{Param,Template};
    let mut p=Project::default();
    p.templates.push(Template{name:"future_hdr".into(),params:vec![],ops:vec![json!({"tool":"set_color_pipeline","settings":{"hlg_input_reference_peak_nits":null}})]});
    assert!(!pipeline::project_uses_hlg_reference_input(&p));
    p.templates[0].ops[0]["settings"]["hlg_input_reference_peak_nits"]=json!(1000.);
    assert!(pipeline::project_uses_hlg_reference_input(&p));
    // A future template does not change the current pipeline.
    pipeline::validate_hlg_reference_input_project(&p).unwrap();
    p.templates[0].ops.clear();
    p.templates[0].params.push(Param{name:"settings".into(),ty:"object".into(),default:Some(json!({"hlg_input_reference_peak_nits":1000.}))});
    assert!(pipeline::project_uses_hlg_reference_input(&p));
    pipeline::validate_hlg_reference_input_project(&p).unwrap();
}
