//! A source-decoder control edit must invalidate decoded windows, not just the
//! whole-frame preview key. Compare the same prepared slot to a new cache.
use kimo_core::{commands::{dispatch,Session},model::Project,render::{self,Cache}};
use serde_json::{json,Value};
use std::process::{Command,Stdio};
#[path="support/fixture_temp.rs"] mod fixture_temp;
use fixture_temp::FixtureDir;

fn call(s:&mut Session,n:&str,a:Value)->Value{dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))}
fn ff(args:&[&str]){
    let o=Command::new("ffmpeg").args(["-v","error","-y","-filter_threads","1"]).args(args)
        .stdin(Stdio::null()).output().expect("ffmpeg");
    assert!(o.status.success(),"ffmpeg {args:?}: {}",String::from_utf8_lossy(&o.stderr));
}
fn marked(path:&str){
    ff(&["-f","lavfi","-i","testsrc2=s=96x64:r=15:d=1.6","-an","-c:v","ffv1","-threads:v","1","-pix_fmt","yuv444p",
        "-color_range","tv","-colorspace","bt709","-color_trc","bt709","-color_primaries","bt709",path]);
}
fn session(path:&str,w:u32,h:u32,fps:u32,duration:f64)->(Session,String){
    let mut s=Session::new();call(&mut s,"project_set",json!({"width":w,"height":h,"fps":fps,"render_quality":"legacy"}));
    let a=call(&mut s,"import_media",json!({"path":path}))["asset_id"].clone();
    let t=call(&mut s,"add_track",json!({}))["track_id"].clone();
    let id=call(&mut s,"add_clip",json!({"track_id":t,"source_type":"media","asset_id":a,"start":0.,"duration":duration,"fit":"stretch"}))["clip_id"].as_str().unwrap().to_string();
    (s,id)
}
#[derive(PartialEq,Eq)]
struct Pixels{decoded:Vec<u8>,rendered:Vec<u32>}
fn sample(p:&Project,cache:&mut Cache,id:&str,indices:&[usize])->Pixels{
    let first=indices[0] as f64/p.fps;let last=indices[indices.len()-1] as f64/p.fps;
    render::prepare_range(p,cache,first,last).unwrap();
    let media=cache.frames_of(id).unwrap();let mut decoded=Vec::new();let mut rendered=Vec::new();
    for &i in indices{
        assert!(media.covers(i,i),"fixture needs actual decoded decoder-grid picture {i}, not held end frame");
        decoded.extend_from_slice(media.get(i).unwrap());
        rendered.extend(render::render_frame(p,i as f64/p.fps,cache).unwrap().d.iter().map(|x|x.to_bits()));
    }
    Pixels{decoded,rendered}
}
fn warm(s:&mut Session,id:&str,indices:&[usize])->Pixels{sample(&s.project,&mut s.cache,id,indices)}
fn cold(s:&Session,id:&str,indices:&[usize])->Pixels{sample(&s.project,&mut Cache::new(),id,indices)}
fn same(a:&Pixels,b:&Pixels,scope:&str){
    assert!(a==b,"{scope}: {} differing decoded bytes / {} differing rendered words, lengths {:?} vs {:?}",
        a.decoded.iter().zip(&b.decoded).filter(|(x,y)|x!=y).count(),a.rendered.iter().zip(&b.rendered).filter(|(x,y)|x!=y).count(),
        (a.decoded.len(),a.rendered.len()),(b.decoded.len(),b.rendered.len()));
}
fn edit_cycle(s:&mut Session,id:&str,indices:&[usize],change:Value){
    let off=warm(s,id,indices);same(&off,&cold(s,id,indices),"initial warm/cold");
    let before=s.cache.decode_window_miss_count();same(&warm(s,id,indices),&off,"initial repeat");assert_eq!(s.cache.decode_window_miss_count(),before,"same decoder policy and window must reuse");
    call(s,"project_set",change);
    // Fresh exact cold decode is the changing-pixel oracle, not merely the
    // new policy flag in the cache key or a different project-level hash.
    let on=cold(s,id,indices);assert!(off.decoded!=on.decoded,"fixture must change actual source decode pixels");
    assert!(off.rendered!=on.rendered,"fixture must change actual rendered pixels");
    let edited=warm(s,id,indices);same(&edited,&on,"warm source must match a fresh cache after policy edit");
    assert_eq!(s.cache.decode_window_miss_count(),before+1,"one changed source decode");
    same(&warm(s,id,indices),&on,"changed repeat");assert_eq!(s.cache.decode_window_miss_count(),before+1,"repeat changed policy reuses decoded window");
    call(s,"undo",json!({}));same(&warm(s,id,indices),&off,"undo returns original actual decoder pixels");
    assert_eq!(s.cache.decode_window_miss_count(),before+2);
    call(s,"redo",json!({}));same(&warm(s,id,indices),&on,"redo returns changed actual decoder pixels");
    assert_eq!(s.cache.decode_window_miss_count(),before+3);
}
#[test]
fn native_frame_blend_edit_invalidates_warm_source_and_reuses_new_window(){
    let d=FixtureDir::new("decode-policy-blend");let path=d.file("marked.mkv");marked(&path);
    let (mut s,id)=session(&path,96,64,30,1.2);
    edit_cycle(&mut s,&id,&[3,4,5,8,9,10,11],json!({"frame_blend_conform":true}));
}
#[test]
fn effective_lanczos_fit_edit_invalidates_warm_source(){
    let d=FixtureDir::new("decode-policy-fit");let path=d.file("marked.mkv");marked(&path);
    let (mut s,id)=session(&path,67,41,15,1.2);
    edit_cycle(&mut s,&id,&[3,4],json!({"linear_blend":true}));
    // Both explicit linear blending and current quality select the same
    // effective source fit. Permit actual composition semantics to differ.
    let a=warm(&mut s,&id,&[3,4]);let before=s.cache.decode_window_miss_count();
    call(&mut s,"project_set",json!({"linear_blend":false,"render_quality":"current"}));
    let b=warm(&mut s,&id,&[3,4]);same(&b,&cold(&s,&id,&[3,4]),"equivalent effective fit");assert!(a.decoded==b.decoded);
    assert_eq!(s.cache.decode_window_miss_count(),before,"same effective Lanczos source fit must continue reusing");
}
#[test]
fn native_hdr_tonemap_edit_invalidates_warm_source(){
    let d=FixtureDir::new("decode-policy-hdr");let sdr=d.file("sdr.mkv");marked(&sdr);let path=d.file("hlg.mkv");
    // Actual SDR->linear->BT2020 HLG transfer, not a relabelled SDR test.
    let vf="zscale=t=linear:m=bt709:p=bt709:tin=bt709:min=bt709:pin=bt709,format=gbrpf32le,zscale=p=bt2020:t=linear:m=bt709:tin=linear:min=bt709:pin=bt709,zscale=t=arib-std-b67:m=bt2020nc:p=bt2020:r=tv:tin=linear:min=bt709:pin=bt2020:npl=100,format=yuv420p10le";
    ff(&["-i",&sdr,"-vf",vf,"-c:v","ffv1","-threads:v","1","-pix_fmt","yuv420p10le","-color_primaries","bt2020","-color_trc","arib-std-b67","-colorspace","bt2020nc","-color_range","tv",&path]);
    let (mut s,id)=session(&path,96,64,15,1.2);edit_cycle(&mut s,&id,&[3,4],json!({"hdr_tonemap":true}));
}
#[test]
fn native_color_tag_sanity_edit_invalidates_warm_source(){
    let d=FixtureDir::new("decode-policy-tag");let correct=d.file("truth.mp4");let path=d.file("mistagged.mp4");
    // Height must be >=720 for the existing mistagged-HD gate. Narrow
    // authored raster and short duration keep the actual decode bounded.
    ff(&["-f","lavfi","-i","testsrc2=s=96x720:r=15:d=0.6","-vf","scale=out_color_matrix=bt709:out_range=tv",
        "-c:v","libx264","-threads:v","1","-pix_fmt","yuv420p","-color_range","tv","-colorspace","bt709","-color_trc","bt709","-color_primaries","bt709",&correct]);
    ff(&["-i",&correct,"-c:v","copy","-bsf:v","h264_metadata=colour_primaries=2:transfer_characteristics=2:matrix_coefficients=5",&path]);
    let (mut s,id)=session(&path,64,96,15,0.4);edit_cycle(&mut s,&id,&[2,3],json!({"color_tag_sanity":true}));
}
