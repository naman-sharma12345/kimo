//! Public native host shutter proof: exact native input ordinals and named
//! moving RGB matte, not a graph-local exposure over frozen pictures.
use kimo_core::commands::{dispatch,Session};
use exr::prelude::*;
use serde_json::{json,Value};
use std::{path::{Path,PathBuf},process::Command};
const W:usize=64;
const H:usize=32;
const PLATE:[[u16;3];12]=[
    [65535,0,0],[0,0,65535],[30000,2200,10000],[10000,32000,35000],
    [50000,2000,1000],[1000,16000,62000],[8000,12000,20000],[62000,500,2500],
    [40000,25000,7000],[1000,62000,30000],[20000,30000,40000],[33000,40000,60000],
];
const MASK:[u16;12]=[8192,57343,32768,4096,49152,16383,9000,25000,60000,5535,4096,54000];
struct Dir(PathBuf);
impl Dir{
    fn new()->Self{
        let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let p=std::env::temp_dir().join(format!("kimo-host-shutter-{}-{stamp}",std::process::id()));
        std::fs::create_dir(&p).unwrap();Self(p)
    }
    fn no_stage(&self){
        assert!(std::fs::read_dir(&self.0).unwrap().all(|e|!e.unwrap().file_name().to_string_lossy().starts_with(".kimo-float-exr-")));
    }
}
impl Drop for Dir{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
fn call(s:&mut Session,n:&str,a:Value)->Value{dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))}
fn make_movie(root:&Path,name:&str,frames:&[[u16;3]])->PathBuf{
    let raw=root.join(format!("{name}.rgb48be"));
    let movie=root.join(format!("{name}.mov"));
    let mut data=Vec::new();
    for f in frames{for _ in 0..W*H{for c in f{data.extend(c.to_be_bytes());}}}
    std::fs::write(&raw,data).unwrap();
    let out=Command::new("ffmpeg").args(["-v","error","-nostdin","-threads","1","-f","rawvideo",
        "-pixel_format","rgb48be","-video_size","64x32","-framerate","96","-i"]).arg(&raw)
        .args(["-frames:v","12","-vf","setsar=1","-c:v","png","-threads:v","1","-pix_fmt","rgb48be",
        "-color_primaries","bt709","-color_trc","linear","-colorspace","rgb","-color_range","pc",
        "-fps_mode","passthrough","-video_track_timescale","96","-movie_timescale","96",
        "-bsf:v","setts=duration=round(1/(96*TB))","-movflags","+write_colr","-f","mov"]).arg(&movie).output().unwrap();
    assert!(out.status.success(),"fixture encode: {}",String::from_utf8_lossy(&out.stderr));
    movie
}
fn add(s:&mut Session,path:&Path)->String{
    let a=call(s,"import_media",json!({"path":path}));
    assert_eq!(a["fps"],json!(96.));
    let id=a["asset_id"].clone();
    call(s,"pin_original_media",json!({"asset_ids":[id]}));
    let t=call(s,"add_track",json!({}))["track_id"].clone();
    let c=call(s,"add_clip",json!({"track_id":t,"source_type":"media","asset_id":id,"start":8./96.,"duration":12./96.}))["clip_id"].as_str().unwrap().to_owned();
    call(s,"set_clip_input_color",json!({"clip_id":c,"gamut":0,"transfer":0}));c
}
fn actual(path:&Path)->Vec<[f32;4]>{
    read_first_rgba_layer_from_file(path,|dim,_|vec![[0.;4];dim.width()*dim.height()],
        |v,pos,(r,g,b,a):(f32,f32,f32,f32)|v[pos.y()*W+pos.x()]=[r,g,b,a]).unwrap().layer_data.channel_data.pixels
}
fn expected(a:usize,b:usize)->[f32;4]{
    let cover=|i:usize|f64::from(MASK[i])/65535.;
    std::array::from_fn(|k|if k==3{((cover(a)+cover(b))/2.) as f32}else{
        ((f64::from(PLATE[a][k])/65535.*cover(a)+f64::from(PLATE[b][k])/65535.*cover(b))/2.) as f32
    })
}
#[test]
fn exact_public_native_source_and_named_matte_per_exposure_sample(){
    let d=Dir::new();
    let plate=make_movie(&d.0,"plate",&PLATE);
    let matte=make_movie(&d.0,"matte",&MASK.map(|a|[a,a,a]));
    let mut s=Session::new();
    call(&mut s,"new_project",json!({"width":W,"height":H,"fps":96,"render_quality":"current"}));
    call(&mut s,"project_set",json!({"auto_motion_blur":0}));
    call(&mut s,"set_color_pipeline",json!({"settings":{"enabled":true,"working_gamut":0,"input_gamut":0,"input_transfer":0,"output_transfer":1}}));
    let m=add(&mut s,&matte);let p=add(&mut s,&plate);
    call(&mut s,"add_vfx_graph",json!({"clip_id":p,"mix":1,"fade":0,"hide_inputs":true,"clip_inputs":{"matte":m},
        "graph":{"nodes":[{"id":"matte","type":"input"},{"id":"out","type":"mask_apply","inputs":{"source":"__frame__","mask":"matte"},"params":{"channel":"red"}}],"output":"out"}}));
    let before=serde_json::to_vec(&s.project).unwrap();
    let arg=|name:&str|json!({"dest_dir":d.0.join(name),"start_frame":2,"frame_count":3,"alpha_mode":"associated",
        "host_shutter":{"output_rate":{"num":24,"den":1},"open_cells":0,"length_cells":2,"curve":"box"}});
    let output=call(&mut s,"export_scene_linear_exr_sequence",arg("proof"));
    assert_eq!(output["fps"],json!(24.));
    assert_eq!(before,serde_json::to_vec(&s.project).unwrap());
    let manifest:Value=serde_json::from_slice(&std::fs::read(d.0.join("proof/manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["format"],"kimo_scene_linear_host_shutter_exr_sequence_v1");
    assert_eq!(manifest["native_media_sources"].as_array().unwrap().len(),2);
    assert!(!d.0.join("proof/.host-shutter-inputs").exists());
    for (i,(a,b)) in [(0,1),(4,5),(8,9)].into_iter().enumerate(){
        let rec=&manifest["frames"][i];
        let k=i+2;
        assert_eq!(rec["host_samples"][0]["native_ordinal"],json!(k*4));
        assert_eq!(rec["host_samples"][1]["native_ordinal"],json!(k*4+1));
        for j in 0..2{
            let selected=rec["host_samples"][j]["media_inputs"].as_array().unwrap();
            assert_eq!(selected.len(),2);
            assert!(selected.iter().all(|x|x["source_ordinal"]==json!(a+j)));
            assert!(selected.iter().all(|x|x["decoded_rgb48be_sha256"].as_str().unwrap().len()==64));
        }
        let pixels=actual(&d.0.join(format!("proof/frame_{k:08}.exr")));
        let want=expected(a,b);
        for v in pixels{for ch in 0..4{
            assert!((v[ch]-want[ch]).abs()<2e-6,"output {k} channel {ch}: actual {}, independent {}",v[ch],want[ch]);
        }}
    }
    // Source content change must fail before publishing any partial output.
    let mut bytes=std::fs::read(&plate).unwrap();let last=bytes.len()-1;
    bytes[last]^=1;std::fs::write(&plate,bytes).unwrap();
    assert!(dispatch(&mut s,"export_scene_linear_exr_sequence",&arg("bad")).is_err());
    assert!(!d.0.join("bad").exists());d.no_stage();
    assert_eq!(before,serde_json::to_vec(&s.project).unwrap());
}
