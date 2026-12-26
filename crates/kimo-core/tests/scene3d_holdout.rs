//! Analytic and public command regressions for depth-only occluder geometry.
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    quality,
    render::{self, Cache},
    scene3d::{self, Scene3D},
    three_d::Camera,
};
use serde_json::{json, Value};

const W: usize = 64;
const H: usize = 48;
fn camera() -> Camera {
    Camera { fov: 2.0 * (0.5f64).atan().to_degrees(), ..Camera::default() }
}
fn scene(look: &str, ss: usize, objects: Vec<Value>) -> Scene3D {
    let (cfg, _) = scene3d::prepare_config(json!({
        "look":look, "ssaa":ss, "objects":objects,
        "ambient":[0.3,0.3,0.3],"env":0,"lights":[],"shadows":false,"ao":0
    })).unwrap();
    serde_json::from_value(cfg).unwrap()
}
fn draw(sc: &Scene3D, t: f64, cam: Camera) -> Frame {
    let _q = quality::enter(true, H);
    let mut f = Frame::new(W,H);
    scene3d::render(sc, &mut f, t, &cam);
    f
}
fn rgba(f: &Frame, x: usize,y:usize) -> [f32;4] {
    f.d[(y*f.w+x)*4..(y*f.w+x)*4+4].try_into().unwrap()
}
fn proxy(center: [f64;3], size: [f64;3]) -> Value {
    json!({"kind":"box","size":size,"pos":center,"holdout":true,
           "color":[1.,0.,1.],"emissive":[1.,0.,1.]})
}
fn visible(center:[f64;3], size:[f64;3]) -> Value {
    json!({"kind":"box","size":size,"pos":center,"color":[0.3,0.7,0.2],"emissive":[0.1,0.2,0.3]})
}
type V = [f64;3];
type Box3 = (V,V); // center,size

// Independent ray oracle: slab intersections in world space, not triangle
// projection/barycentric implementation. Ray parameter is view-axis depth.
// Camera world vector is R_y(R_x(R_z(ray))), in closed-form rotations.
fn ray(cam: Camera,x:f64,y:f64) -> (V,V) {
    let f = (H as f64 / 2.) / (cam.fov.to_radians()/2.).tan();
    let (s,c) = cam.roll.to_radians().sin_cos();
    let [a,b,d] = [(x-W as f64/2.)/f,(y-H as f64/2.)/f,1.];
    let [a,b,d] = [a*c-b*s,a*s+b*c,d];
    let (s,c) = cam.tilt.to_radians().sin_cos();
    let [a,b,d] = [a,b*c-d*s,b*s+d*c];
    let (s,c) = cam.pan.to_radians().sin_cos();
    ([cam.pos[0],cam.pos[1],cam.pos[2]-f],[a*c+d*s,b,-a*s+d*c])
}
fn depth(origin:V, ray:V, b:Box3) -> f64 {
    let (center,size) = b;
    let (mut near,mut far) = (f64::NEG_INFINITY,f64::INFINITY);
    for i in 0..3 {
        let (lo,hi) = (center[i]-size[i]/2.,center[i]+size[i]/2.);
        if ray[i].abs()<1e-13 {
            if origin[i]<lo || origin[i]>hi { return f64::INFINITY; }
        } else {
            let (t0,t1) = ((lo-origin[i])/ray[i],(hi-origin[i])/ray[i]);
            near=near.max(t0.min(t1)); far=far.min(t0.max(t1));
        }
    }
    if far<near || far<2. { f64::INFINITY }
    else if near>=2. { near }
    else { far } // no artificial near-plane cap, use first surviving exit
}
fn check_ray_oracle(look:&str, ss:usize, cam:Camera, hold:Box3, obs:&[Box3]) {
    let mut objects = vec![proxy(hold.0,hold.1)];
    objects.extend(obs.iter().map(|(c,s)|visible(*c,*s)));
    let f=draw(&scene(look,ss,objects),0.,cam);
    let (mut covered,mut held,mut partial)=(0,0,0);
    for y in 0..H { for x in 0..W {
        let mut n=0;
        for sy in 0..ss { for sx in 0..ss {
            let (o,r) = ray(cam,x as f64+(sx as f64+0.5)/ss as f64,y as f64+(sy as f64+0.5)/ss as f64);
            let zh=depth(o,r,hold) as f32;
            let z=obs.iter().map(|b|depth(o,r,*b) as f32).fold(f32::INFINITY,f32::min);
            n+=usize::from(z<zh);
            held+=usize::from(z.is_finite() && z>=zh);
        }}
        let a=rgba(&f,x,y);
        let want=n as f32/(ss*ss) as f32;
        assert_eq!(a[3],want,"{look} ss{ss} camera{cam:?} ({x},{y})");
        if n==0 { assert_eq!(a,[0.;4],"no hidden RGB at {x},{y}"); }
        covered+=n;
        partial+=usize::from(n!=0 && n!=ss*ss);
    }}
    assert!(covered>0 && held>0);
    // The fixture uses non-integer projected borders; higher SSAA must
    // recover fractional coverage, not threshold after resolve.
    if ss>1 { assert!(partial>0); }
}

#[test]
fn boxes_match_independent_ray_depth_and_coverage_at_all_sample_rates() {
    let hold=([0.,0.,24.],[12.,14.,4.]);
    let far=([0.,0.,70.],[40.,40.,4.]);
    let close=([2.,0.,-12.],[7.,10.,2.]);
    for look in ["studio","basic"] {
        for ss in [1,2,4] {
            check_ray_oracle(look,ss,camera(),hold,&[far]);
            check_ray_oracle(look,ss,camera(),hold,&[far,close]);
            // A co-depth box must lose at each sample where depth is equal.
            let f=draw(&scene(look,ss,vec![visible(hold.0,hold.1),proxy(hold.0,hold.1)]),0.,camera());
            assert!(f.d.iter().all(|v|*v==0.));
        }
    }
}

#[test]
fn camera_translation_yaw_roll_and_near_crossing_match_independent_slabs() {
    let mut cam=camera();
    cam.pos=[3.,-2.,5.]; cam.pan=5.; cam.tilt=-2.; cam.roll=7.;
    let hold=([0.,0.,24.],[12.,14.,4.]); let far=([0.,0.,70.],[40.,40.,4.]);
    for look in ["studio","basic"] {
        check_ray_oracle(look,2,cam,hold,&[far]);
        // Front surface is outside the near plane. Shift across one side
        // of view so a clipped side and the exit surface cover only part.
        let near=([1.5,0.,-47.],[1.6,1.9,6.]);
        let back=([0.,0.,5.],[66.,49.,2.]);
        check_ray_oracle(look,2,camera(),near,&[back]);
    }
}

#[test]
fn proxy_order_and_materials_do_not_change_visible_rgba() {
    let h=proxy([0.,0.,24.],[12.,14.,4.]);let v=visible([0.,0.,70.],[40.,40.,4.]);
    for look in ["studio","basic"] {
        let a=draw(&scene(look,4,vec![v.clone(),h.clone()]),0.,camera());
        let mut other=h.clone();
        other["color"]=json!([0.,1.,0.]); other["emissive"]=json!([0.,1.,0.]);
        other["metal"]=json!(1.); other["rough"]=json!(0.01);
        let b=draw(&scene(look,4,vec![other,v.clone()]),0.,camera());
        assert_eq!(a.d,b.d);
        let mut clear=Frame::new(W,H); clear.d.fill(0.75);
        let _q=quality::enter(true,H);
        scene3d::render(&scene(look,2,vec![h.clone()]),&mut clear,0.,&camera());
        assert!(clear.d.iter().all(|v|*v==0.),"proxy-only RGBA is clear, including dirty destination");
        let mut glass=visible([0.,0.,-16.],[6.,6.,1.]);
        glass["opacity"]=json!(0.35);
        let front=draw(&scene(look,1,vec![glass.clone()]),0.,camera());
        let over=draw(&scene(look,1,vec![h.clone(),glass.clone()]),0.,camera());
        assert_eq!(front.d,over.d,"translucent foreground still composites");
        glass["pos"]=json!([0.,0.,70.]);
        let behind=draw(&scene(look,1,vec![glass,h.clone()]),0.,camera());
        assert!(behind.d.iter().all(|v|*v==0.),"rear translucent geometry is held out");
    }
}

#[test]
fn mesh_hole_is_geometry_not_an_image_mask() {
    // One near planar frame with four strips surrounding an aperture.
    let quad=|x0:f64,y0:f64,x1:f64,y1:f64|[[x0,y0,24., x1,y0,24., x1,y1,24.],[x0,y0,24., x1,y1,24., x0,y1,24.]];
    let tris=[quad(-30.,-30.,-3.,30.),quad(3.,-30.,30.,30.),quad(-3.,-30.,3.,-4.),quad(-3.,4.,3.,30.)].concat();
    let m=json!({"kind":"mesh","holdout":true,"tris":tris});
    for look in ["studio","basic"] {
        let f=draw(&scene(look,4,vec![m.clone(),visible([0.,0.,70.],[60.,60.,1.])]),0.,camera());
        assert_eq!(rgba(&f,32,24)[3],1.);
        assert_eq!(rgba(&f,38,24),[0.;4]);
        assert_eq!(rgba(&f,24,24),[0.;4]);
        assert_eq!(rgba(&f,32,30),[0.;4]);
        assert!(f.d.chunks_exact(4).any(|p|p[3]>0. && p[3]<1.));
    }
}

#[test]
fn proxy_does_not_cast_shadows() {
    // Holdout lies to the left of the shot but between its directional light
    // and the visible box. If included in the old shadow-caster map it may
    // occlude illumination even though no camera samples hit it.
    for look in ["studio","basic"] {
        let mut a=scene(look,1,vec![visible([0.,0.,30.],[18.,18.,6.])]);
        a.lights=serde_json::from_value(json!([{"kind":"directional","dir":[1.,0.,0.1],"intensity":1.4}])).unwrap();
        a.shadows=true; a.env=0.;
        let mut b=a.clone();
        b.objects.push(serde_json::from_value(proxy([-100.,0.,20.],[40.,40.,80.])).unwrap());
        let fa=draw(&a,0.,camera()); let fb=draw(&b,0.,camera());
        assert_eq!(fa.d,fb.d,"off-screen proxy affects neither shadow extent nor shading");
        assert!(fa.d.chunks_exact(4).any(|p|p[3]==1. && p[0]>0.1));
    }
}

#[test]
fn parented_proxy_resolves_at_each_shutter_sample() {
    let mut h=proxy([0.,0.,24.],[12.,14.,4.]);h["parent"]=json!(0);
    let parent=json!({"kind":"null","keys":[{"t":0.,"pos":[-18.,0.,0.]},{"t":1.,"pos":[18.,0.,0.]}]});
    for look in ["studio","basic"] {
        let mut sc=scene(look,2,vec![parent.clone(),h.clone(),visible([0.,0.,70.],[48.,40.,4.])]);
        let left=draw(&sc,0.25,camera());let right=draw(&sc,0.75,camera());
        assert_ne!(left.d,right.d);
        // Explicit independent shutter time calculation and straight-alpha
        // premultiplied sum. Every sample uses its own camera and proxy pose.
        sc.shutter_deg=360.;sc.blur_samples=4;
        let cam_at=|off:f64|Camera{pos:[off*80.,0.,0.],..camera()};
        let mut got=Frame::new(W,H);
        let _q=quality::enter(true,H);
        scene3d::render_blur(&sc,&mut got,0.5,8.,&cam_at);
        let mut want=vec![0f32;4*W*H];
        for k in 0..4 {let off=((k as f64+0.5)/4.-0.5)/8.;let f=draw(&sc,0.5+off,cam_at(off));
            for (dst,src) in want.chunks_exact_mut(4).zip(f.d.chunks_exact(4)) {
                for c in 0..3 {dst[c]+=src[c]*src[3];}dst[3]+=src[3];}}
        for (p,e) in got.d.chunks_exact(4).zip(want.chunks_exact_mut(4)) {
            if e[3]>0. {for c in 0..3 {e[c]/=e[3];}} else {e[..3].fill(0.);}
            e[3]/=4.;
            for c in 0..4 {assert!((p[c]-e[c]).abs()<1e-6,"{look} {p:?} {e:?}");}
        }
    }
}

fn call(s:&mut Session,n:&str,a:Value)->Value {
    dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))
}
fn blank() -> (Session, String) {
    let mut s=Session::new();
    call(&mut s,"project_set",json!({"width":W,"height":H,"fps":24,"render_quality":"current"}));
    let track=call(&mut s,"add_track",json!({}))["track_id"].as_str().unwrap().to_owned();
    (s,track)
}
fn add(s:&mut Session,track:&str,cfg:Value)->Value {
    call(s,"add_scene3d",json!({"track_id":track,"start":0.,"duration":1.,"config":cfg}))
}
fn saved(path: &std::path::Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn invalid_configs_and_project_quality_are_transactional() {
    let (mut s,tr)=blank();
    let before=serde_json::to_vec(&s.project).unwrap();
    let undo=s.undo.len();
    for cfg in [
        json!({"objects":[{"holdout":"true"}]}),
        json!({"objects":[{"holdout":true,"opacity":0.5}]}),
        json!({"objects":[{"holdout":true,"catcher":true}]}),
        json!({"objects":[{"holdout":true,"kind":"null"}]}),
        json!({"objects":[{"holdout":true,"kind":"mesh","tris":[]}]}),
        json!({"objects":[{"holdout":true,"kind":"mesh","tris":[[0,0,0,1,1,1,2,2,2]]}]}),
        json!({"objects":[{"holdout":true,"size":[0,1,1]}]}),
        json!({"objects":[{"holdout":true,"parent":0}]}),
        json!({"objects":[{"holdout":true,"parent":1},{"kind":"null","parent":0}]}),
        json!({"objects":[{"holdout":true,"keys":[{"t":0.,"scale":1.},{"t":1.,"scale":-1.}]}]}),
        json!({"objects":[{"holdout":true,"keys":[{"t":0.,"pos":0.},{"t":0.,"pos":1.}]}]}),
        json!({"objects":[{"holdout":true}],"ao":0.01}),
        json!({"objects":[{"holdout":true}],"dof":0.01}),
        json!({"objects":[{"holdout":true}],"ssaa":5}),
    ] {
        assert!(dispatch(&mut s,"add_scene3d",&json!({"track_id":tr,"start":0.,"duration":1.,"config":cfg})).is_err(),"{cfg}");
        assert_eq!(before,serde_json::to_vec(&s.project).unwrap());
        assert_eq!(undo,s.undo.len());
    }
    let (cfg,_)=scene3d::prepare_config(json!({"objects":[{"holdout":true}]})).unwrap();
    assert_eq!(cfg["ao"],0.);
    add(&mut s,&tr,json!({"look":"basic","objects":[{"holdout":true}]}));
    let prior=serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(&mut s,"project_set",&json!({"render_quality":"legacy"})).is_err());
    assert_eq!(prior,serde_json::to_vec(&s.project).unwrap());
}

#[test]
fn command_project_composites_plate_through_geometry_and_round_trips() {
    let (mut s,tr)=blank();
    call(&mut s,"add_clip",json!({"track_id":tr,"source_type":"solid","color":[0.17,0.25,0.55],"start":0.,"duration":1.}));
    let baseline=render::render_frame(&s.project,0.,&Cache::new()).unwrap();
    let t2=call(&mut s,"add_track",json!({}))["track_id"].as_str().unwrap().to_owned();
    call(&mut s,"set_camera_keyframe",json!({"property":"cam_fov","time":0.,"value":camera().fov}));
    add(&mut s,&t2,json!({"look":"studio","ssaa":2,"ao":0,"shadows":false,"objects":[proxy([0.,0.,24.],[12.,14.,4.]),visible([0.,0.,70.],[40.,40.,4.])]}));
    let f=render::render_frame(&s.project,0.,&Cache::new()).unwrap();
    assert_eq!(rgba(&f,32,24),rgba(&baseline,32,24));
    assert_ne!(rgba(&f,39,24),rgba(&baseline,39,24));
    let dir=std::env::temp_dir().join(format!("kimo_holdout_scene_{}",std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();let p=dir.join("project.kimo");
    call(&mut s,"save_project",json!({"path":p}));
    let v=saved(&p);assert_eq!(v["kimo"]["schema_version"],3);
    let mut r=Session::new();call(&mut r,"load_project",json!({"path":p}));
    assert_eq!(render::render_frame(&r.project,0.,&Cache::new()).unwrap().d,f.d);
    let mut bad=v.clone();bad["kimo"]["schema_version"]=json!(2);
    std::fs::write(&p,serde_json::to_vec(&bad).unwrap()).unwrap();
    let old=serde_json::to_vec(&r.project).unwrap();
    assert!(dispatch(&mut r,"load_project",&json!({"path":p})).unwrap_err().contains("schema_version"));
    assert_eq!(old,serde_json::to_vec(&r.project).unwrap());
    bad=v;
    bad["tracks"][1]["clips"][0]["source"]["ao"]=json!(0.4);
    std::fs::write(&p,serde_json::to_vec(&bad).unwrap()).unwrap();
    assert!(dispatch(&mut r,"load_project",&json!({"path":p})).unwrap_err().contains("ao=0"));
    assert_eq!(old,serde_json::to_vec(&r.project).unwrap());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn history_only_holdouts_force_schema_three_and_restore_exactly() {
    let (mut s,tr)=blank();
    let id=add(&mut s,&tr,json!({"objects":[{"holdout":true}]}))["clip_id"].clone();
    call(&mut s,"checkpoint",json!({"name":"holdout"}));
    call(&mut s,"undo",json!({"steps":1}));
    assert!(s.project.find_clip(id.as_str().unwrap()).is_none());
    let dir=std::env::temp_dir().join(format!("kimo_holdout_history_{}",std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();let p=dir.join("project.kimo");
    call(&mut s,"save_project",json!({"path":p,"with_history":false}));
    assert_eq!(saved(&p)["kimo"]["schema_version"],2);
    call(&mut s,"save_project",json!({"path":p,"with_history":true,"history_steps":0}));
    assert_eq!(saved(&p)["kimo"]["schema_version"],3);
    let mut r=Session::new();
    call(&mut r,"load_project",json!({"path":p,"with_history":true,"restore":true}));
    call(&mut r,"restore",json!({"name":"holdout"}));
    assert!(r.project.find_clip(id.as_str().unwrap()).is_some());
    // A forged history whose project is unchanged and whose hash is valid
    // must still fail atomically if the snapshot is an invalid holdout.
    let hp=p.with_file_name("project.kimo.history");let mut history=saved(&hp);
    history["checkpoints"][0][1]["tracks"][0]["clips"][0]["source"]["objects"][0]["opacity"]=json!(0.2);
    std::fs::write(&hp,serde_json::to_vec(&history).unwrap()).unwrap();
    let before=serde_json::to_vec(&r.project).unwrap();let n=r.undo.len();
    assert!(dispatch(&mut r,"load_project",&json!({"path":p,"with_history":true})).unwrap_err().contains("history snapshot"));
    assert_eq!(before,serde_json::to_vec(&r.project).unwrap());assert_eq!(n,r.undo.len());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn old_no_holdout_scene_serde_and_pixels_are_unchanged_by_false_field() {
    let raw=json!({"look":"basic","ssaa":1,"objects":[visible([0.,0.,0.],[16.,16.,4.])]});
    let a:Scene3D=serde_json::from_value(raw.clone()).unwrap();
    let mut other=raw;other["objects"][0]["holdout"]=json!(false);
    let b:Scene3D=serde_json::from_value(other).unwrap();
    assert_eq!(serde_json::to_value(&a).unwrap(),serde_json::to_value(&b).unwrap());
    assert!(serde_json::to_value(&a).unwrap()["objects"][0].get("holdout").is_none());
    assert_eq!(draw(&a,0.,camera()).d,draw(&b,0.,camera()).d);
}

#[test]
fn nested_holdout_requires_schema3_and_incompatible_basic_quality_is_rejected() {
    let (mut s,tr)=blank();
    let id=add(&mut s,&tr,json!({"look":"basic","objects":[{"holdout":true}]}))["clip_id"].clone();
    call(&mut s,"group_clips",json!({"clip_ids":[id]}));
    let before=serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(&mut s,"project_set",&json!({"render_quality":"legacy"})).is_err());
    assert_eq!(before,serde_json::to_vec(&s.project).unwrap());
    let p=std::env::temp_dir().join(format!("kimo_holdout_nested_{}.kimo",std::process::id()));
    call(&mut s,"save_project",json!({"path":p}));
    assert_eq!(saved(&p)["kimo"]["schema_version"],3);
    let mut r=Session::new(); call(&mut r,"load_project",json!({"path":p}));
    std::fs::remove_file(p).unwrap();
}

#[test]
fn autosave_keeps_required_compatibility_header() {
    let (mut s,tr)=blank();
    let dir=std::env::temp_dir().join(format!("kimo_holdout_auto_{}",std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    call(&mut s,"set_autosave",json!({"enabled":true,"interval_s":0.,"dir":dir}));
    add(&mut s,&tr,json!({"objects":[{"holdout":true}]}));
    let list=call(&mut s,"list_autosaves",json!({}));
    call(&mut s,"set_autosave",json!({"enabled":false}));
    let path=std::path::Path::new(list["autosaves"][0]["path"].as_str().unwrap());
    assert_eq!(saved(path)["kimo"]["schema_version"],3);
    let mut r=Session::new();call(&mut r,"load_project",json!({"path":path}));
    std::fs::remove_dir_all(dir).unwrap();
}
