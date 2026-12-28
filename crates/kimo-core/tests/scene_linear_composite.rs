//! Joint native plate/CG/catcher regression. The mixed silhouette pixel is
//! analytically half lit plate and half opaque CG, not a product of averages.
use exr::prelude::*;
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    threed::{scene::Scene, scene_beauty, shadow_catcher},
};
use serde_json::{json, Value};
#[path = "support/fixture_temp.rs"]
mod fixture_temp;
use fixture_temp::FixtureDir;
use std::path::Path;
const N: usize = 5;
const PLATE: [f32; 4] = [4., -0.5, 1.25, 1.];

fn args() -> Value {
    let v = |p: [f64; 3]| json!({"position":p,"normal":[0,0,-1],"uv":[0,0],"tangent":[1,0,0,-1]});
    json!({"scene":{
        "sources":[{"kind":"stream","stream":{"vertices":[v([-10.,-10.,0.]),v([0.,-10.,0.]),v([0.,10.,0.]),v([-10.,10.,0.])],"indices":[[0,2,1],[0,3,2]]}}],
        "nodes":[{"source":0,"world":[[1,0,0,0],[0,1,0,0],[0,0,1,2],[0,0,0,1]],"material":0}],
        "materials":[{"albedo":[0.5,0.5,0.5],"metallic":0,"roughness":0.5,"base":null,"metal_rough":null,"occlusion":null,"normal":null,"ao_strength":1,"normal_scale":1,"double_sided":false}],
        "lights":[{"kind":"directional","travel_direction":[0,0,1],"radiance":[3,2,4]}],
        "camera":{"eye":[0,0,0],"pan":0,"tilt":0,"roll":0,"sensor_height":1,"focal_length":1,"near":0.1}},
        "options":{"receiver":{"center":[0,0,4],"normal":[0,0,-1],"u_axis":[1,0,0],"half_size":[10,10]},"ambient_irradiance":[1,2,0],"pixel_grid":2},
        "width":N,"height":N,"gamut_id":3,"reference_white_nits":100})
}
fn plate(n: usize, c: [f32; 4]) -> Frame {
    Frame { w:n,h:n,d:c.repeat(n*n) }
}
fn rendered(a: &Value, p: Frame) -> scene_beauty::composite::CompositeOutput {
    let sc: Scene = serde_json::from_value(a["scene"].clone()).unwrap();
    let o: shadow_catcher::Options = serde_json::from_value(a["options"].clone()).unwrap();
    scene_beauty::composite::render(&sc, p, &o).unwrap()
}
fn close(a: f32, b: f32) { assert!((a-b).abs() <= 2e-6 * b.abs().max(1.), "{a} vs {b}"); }
fn pix(p: &Frame, x: usize, y: usize) -> [f32; 4] { let i=(y*p.w+x)*4; p.d[i..i+4].try_into().unwrap() }

#[test]
fn mixed_silhouette_joint_samples_match_geometry_oracle_not_product_of_averages() {
    let a = args();
    let sc: Scene = serde_json::from_value(a["scene"].clone()).unwrap();
    let o: shadow_catcher::Options = serde_json::from_value(a["options"].clone()).unwrap();
    let beauty_opts=scene_beauty::Options{ambient_irradiance:o.ambient_irradiance,suns:vec![],area_lights:vec![],pixel_grid:2,lens:None};
    let b=scene_beauty::render(&sc,N,N,&beauty_opts).unwrap();
    let t=shadow_catcher::render(&sc,N,N,&o).unwrap();
    let comp=rendered(&a,plate(N,PLATE));
    for y in 0..N { for x in 0..N {
        // The pinhole ray has x sign = x+offset-N/2. At the left
        // half-plane the CG is in front (z=2 vs receiver z=4) and
        // casts a shadow, at the right half it misses and plate is lit.
        let coverage=if x<N/2 {1.} else if x==N/2 {0.5} else {0.};
        let i=(y*N+x)*4;
        assert_eq!(b.associated_rgba[i+3],coverage);
        let expected=1.-coverage;
        let got=pix(&comp.frame,x,y);
        for j in 0..3 {
            close(got[j], b.associated_rgba[i+j]+PLATE[j]*expected);
        }
        assert_eq!(got[3],1.);
        if x==N/2 {
            // Independent transfer from ambient / (ambient + directional)
            // is [1/4,1/2,0] on CG-covered half, [1,1,1] on uncovered half.
            for (j,blocked) in [0.25,0.5,0.].into_iter().enumerate() {
                close(t.transfer.d[i+j],(1.+blocked)*0.5);
                let wrong=b.associated_rgba[i+j]+PLATE[j]*t.transfer.d[i+j]*expected;
                assert!((got[j]-wrong).abs()>0.05, "separate averaged passes must disagree at edge channel {j}");
            }
        }
    }}
    assert_eq!(comp.stats.beauty.covered_subsamples,50);
    assert_eq!(comp.stats.plate_subsamples,50);
    assert_eq!(comp.stats.receiver.receiver_subsamples,50);
    assert_eq!(comp.stats.receiver.blocked_rays,0,"no shadow traced where CG already wins");
    assert_eq!(comp.stats.traversal_work,comp.stats.beauty.traversal_work+comp.stats.receiver.traversal_work);
    // Independent high-resolution sample-lattice oracle: actual 1x1 ray
    // beauty/catcher results on a doubled camera raster; per-sample composite
    // first, box integrate 2x2 afterward. No composite routine in the reference.
    let mut hi_b=beauty_opts.clone(); hi_b.pixel_grid=1;
    let mut hi_t=o.clone(); hi_t.pixel_grid=1;
    let bb=scene_beauty::render(&sc,N*2,N*2,&hi_b).unwrap();
    let tt=shadow_catcher::render(&sc,N*2,N*2,&hi_t).unwrap();
    for y in 0..N { for x in 0..N { for j in 0..3 {
        let mut sum=0f64;
        for v in 0..2 { for u in 0..2 {
            let i=((y*2+v)*N*2+x*2+u)*4;
            sum+=bb.associated_rgba[i+j] as f64+PLATE[j] as f64*tt.transfer.d[i+j] as f64*(1.-bb.associated_rgba[i+3] as f64);
        }}
        close(pix(&comp.frame,x,y)[j],(sum/4.) as f32);
    }}}
    assert_eq!(comp.frame.d,rendered(&a,plate(N,PLATE)).frame.d);
}

#[test]
fn actual_visible_plate_shadow_retains_signed_hdr_and_analytic_irradiance_ratio() {
    let mut a=args();
    // The receiver's rightmost x <= 1.8 at z=4; the hard light travels
    // in +x,+z, so tracing from the receiver toward it crosses z=2 at
    // x<=-0.2 inside the left CG plane. Rightmost pixels see ONLY shadowed
    // plate (no visible CG). Irradiance is radiance * cos(45 degrees).
    a["scene"]["lights"][0]["travel_direction"]=json!([1,0,1]);
    let out=rendered(&a,plate(N,PLATE));
    let got=pix(&out.frame,N-1,N/2);
    for (j,(amb,rad)) in [(1.,3.),(2.,2.),(0.,4.)].into_iter().enumerate() {
        let ratio=amb/(amb+rad/std::f64::consts::SQRT_2);
        close(got[j],(PLATE[j] as f64*ratio) as f32);
    }
    assert!(got[0]>1. && got[1]<0.);
    assert_eq!(got[3],1.);
    assert_eq!(out.stats.beauty.covered_subsamples,50);
    assert_eq!(out.stats.receiver.receiver_subsamples,50);
    assert_eq!(out.stats.receiver.blocked_rays,50);
}

#[test]
fn receiver_depth_hides_cg_without_painting_geometry_and_identity_preserves_signed_bits() {
    let mut a=args();
    a["options"]["receiver"]["center"]=json!([0,0,1]);
    let p=plate(N,PLATE);
    let behind=rendered(&a,plate(N,PLATE));
    assert_eq!(behind.frame.d,p.d);
    assert_eq!(behind.stats.beauty.covered_subsamples,0);
    assert_eq!(behind.stats.receiver_hidden_cg_subsamples,50);
    // Exact camera-depth tie at the center ray and a covering rectangle.
    a["options"]["pixel_grid"]=json!(1);
    a["options"]["receiver"]["center"]=json!([0,0,2]);
    a["scene"]["lights"]=json!([]);
    assert_eq!(pix(&rendered(&a,plate(N,PLATE)).frame,0,N/2),PLATE);
    // A receiver misses camera rays, so it cannot block an actual CG draw.
    a["options"]["receiver"]["center"]=json!([100,0,1]);
    let front=rendered(&a,plate(N,PLATE));
    assert!(front.stats.beauty.covered_subsamples>0);
    assert_ne!(pix(&front.frame,0,N/2),PLATE);
    assert_eq!(pix(&front.frame,N-1,N/2),PLATE);
    // No geometry / no shadow must retain even negative-zero plate samples.
    a["scene"]["nodes"]=json!([]);
    let signed=plate(N,[-0.0,-2.0,8.0,1.]);
    let untouched=rendered(&a,plate(N,[-0.0,-2.0,8.0,1.]));
    assert_eq!(signed.d.iter().map(|v|v.to_bits()).collect::<Vec<_>>(),untouched.frame.d.iter().map(|v|v.to_bits()).collect::<Vec<_>>());
}

fn write_plate(path: &str, alpha: f32) {
    use exr::meta::attribute::{Chromaticities, AttributeValue};
    let (p,w)=kimo_core::color::managed::chroma(3);
    let xy=|q:[f64;2]|Vec2(q[0] as f32,q[1] as f32);
    let mut attr=LayerAttributes::named("opaque-float-plate");
    attr.white_luminance=Some(100.);
    attr.adopted_neutral=Some(xy(w));
    attr.other.insert(Text::from("kimoAlphaMode"),AttributeValue::Text(Text::from("straight")));
    attr.other.insert(Text::from("kimoCameraModel"),AttributeValue::Text(Text::from("pinhole")));
    let l=Layer::new((N,N),attr,Encoding::SMALL_FAST_LOSSLESS,SpecificChannels::rgba(|_|(PLATE[0],PLATE[1],PLATE[2],alpha)));
    let mut image=Image::from_layer(l);
    image.attributes.chromaticities=Some(Chromaticities{red:xy(p[0]),green:xy(p[1]),blue:xy(p[2]),white:xy(w)});
    image.write().non_parallel().to_file(path).unwrap();
}
fn read_rgba(path: &str) -> Vec<f32> {
    read_first_rgba_layer_from_file(path,|res,_|vec![0.;res.area()*4],|pixels,pos,(r,g,b,a):(f32,f32,f32,f32)|{
        let i=(pos.y()*N+pos.x())*4; pixels[i..i+4].copy_from_slice(&[r,g,b,a]);
    }).unwrap().layer_data.channel_data.pixels
}
#[test]
fn registered_native_float_exr_atomic_transport_color_and_unsupported_inputs() {
    let d=FixtureDir::new("joint-native-composite");
    let src=d.file("plate.exr");write_plate(&src,1.);
    let alpha=d.file("non-opaque.exr");write_plate(&alpha,0.75);
    let dest=d.file("composite.exr");
    let mut a=args();a["path"]=json!(dest);a["plate"]=json!({"path":src,"camera_registered":true,"alpha_mode":"straight"});
    let mut s=Session::new();let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();
    let result=dispatch(&mut s,"render_scene3d_linear_composite",&a).unwrap();
    assert_eq!(result["alpha_mode"],"associated");assert_eq!(result["tone_map"],false);
    assert_eq!(result["camera_model"],"pinhole");assert_eq!(result["stats"]["plate_subsamples"],50);
    assert_eq!(read_rgba(&dest),rendered(&a,plate(N,PLATE)).frame.d);
    let info=kimo_core::color::interchange::exr_info(&dest).unwrap();
    assert!(info["layers"][0]["channels"].as_array().unwrap().iter().all(|v|v["sample_type"]=="F32"));
    assert_eq!(info["layers"][0]["chromaticities_xy"],kimo_core::color::interchange::exr_info(&src).unwrap()["layers"][0]["chromaticities_xy"]);
    let finished=std::fs::read(&dest).unwrap();
    assert!(dispatch(&mut s,"render_scene3d_linear_composite",&a).unwrap_err().contains("exists"));
    assert_eq!(std::fs::read(&dest).unwrap(),finished);
    for (i,key) in ["transparent","unregistered","wrong-gamut","unsupported-aperture","bad-axis"].into_iter().enumerate() {
        let mut bad=a.clone();let target=d.file(&format!("bad-{i}.exr"));bad["path"]=json!(target);
        match key {
            "transparent"=>bad["plate"]["path"]=json!(alpha),
            "unregistered"=>bad["plate"]["camera_registered"]=json!(false),
            "wrong-gamut"=>bad["gamut_id"]=json!(0),
            "unsupported-aperture"=>bad["options"]["lens"]=json!({"focus_distance":4.,"aperture_radius":0.5,"samples":4}),
            "bad-axis"=>bad["options"]["receiver"]["u_axis"]=json!([0,0,-1]),
            _=>unreachable!()
        }
        assert!(dispatch(&mut s,"render_scene3d_linear_composite",&bad).is_err(),"{key}");
        assert!(!Path::new(&target).exists(),"{key}");
    }
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);assert_eq!(s.undo.len(),undo);
}
