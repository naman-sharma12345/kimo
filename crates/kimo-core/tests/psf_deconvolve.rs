//! Public command registration, physical forward-model checks, and transparency invariants.
use kimo_core::{
    commands::{dispatch, Session},
    effects::{self, Frame, Params},
    keyframe::Prop,
};
use serde_json::json;

fn knobs(sx: f64, sy: f64, it: f64, reg: f64, mix: f64) -> Params {
    [("sigma_x", sx), ("sigma_y", sy), ("iterations", it), ("regularization", reg), ("amount", mix)]
        .into_iter().map(|(k, v)| (k.to_owned(), Prop::new(v))).collect()
}
fn run(f: &mut Frame, params: &Params) -> Result<(), String> {
    effects::apply("psf_deconvolve", params, &Default::default(), f, 0.0, 0)
}

#[test]
fn registered_psf_recovers_signed_hdr_cosine_from_known_optical_blur() {
    // A cosine is an exact eigenimage of a sampled Gaussian under reflecting boundaries.
    // Synthesize the blurred observation analytically, not by calling the engine's kernel.
    let (w, h, sigma, mode) = (48usize, 8usize, 1.2f64, 12usize);
    let omega = std::f64::consts::PI * mode as f64 / w as f64;
    let r = (3.0 * sigma).ceil() as i32;
    let taps = (-r..=r).map(|i| { let wt = (-0.5 * (i as f64 / sigma).powi(2)).exp(); (i, wt) }).collect::<Vec<_>>();
    let gain = taps.iter().map(|(i, k)| k * (omega * f64::from(*i)).cos()).sum::<f64>() / taps.iter().map(|(_, k)| k).sum::<f64>();
    let mut ss = Session::new();
    dispatch(&mut ss, "project_set", &json!({"width":48, "height":16, "fps":24})).unwrap();
    let track = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].clone();
    let id = dispatch(&mut ss, "add_clip", &json!({"track_id":track,"source_type":"solid","start":0,"duration":1,"color":[0.0,0.0,0.0]})).unwrap()["clip_id"].as_str().unwrap().to_owned();
    dispatch(&mut ss,"add_effect",&json!({"clip_id":id,"kind":"psf_deconvolve","params":{"sigma_x":sigma,"sigma_y":0.0,"iterations":5,"regularization":0.03}})).unwrap();
    let fx = &ss.project.find_clip(&id).unwrap().effects[0];
    let truth: Vec<_> = (0..w*h).map(|i| 1.0 + 3.0 * (omega * ((i % w) as f64 + 0.5)).cos()).collect();
    let mut f = Frame::new(w, h);
    for (p, real) in f.d.chunks_exact_mut(4).zip(&truth) {
        let obs = (1.0 + gain * (real - 1.0)) as f32;
        p.copy_from_slice(&[obs, -obs, 6.0, 1.0]);
    }
    let mse = |f: &Frame| f.d.chunks_exact(4).zip(&truth).map(|(p, y)| (f64::from(p[0]) - y).powi(2)).sum::<f64>() / truth.len() as f64;
    let before = mse(&f);
    effects::apply(&fx.kind,&fx.params,&fx.strings,&mut f,0.0,0).unwrap();
    let after = mse(&f);
    eprintln!("cosine fixture, MSE before {before:.8}, after {after:.8}");
    assert!(after < before * 0.1, "restoration should improve known-PSF fixture: {before} -> {after}");
    for p in f.d.chunks_exact(4) {
        assert_eq!(p[1], -p[0]);
        assert_eq!(p[2], 6.0);
        assert_eq!(p[3], 1.0);
    }
}

#[test]
fn soft_matte_flat_color_and_hidden_pixels_do_not_bleed() {
    let (w,h) = (13,4);
    let mut f = Frame::new(w,h);
    for (i,p) in f.d.chunks_exact_mut(4).enumerate() {
        let alpha = [0.0, 0.125, 0.5, 1.0][i % 4];
        p.copy_from_slice(if alpha == 0.0 { &[9000.0,-9000.0,7.0,0.0] } else { &[-2.0,0.2,4.0,1.0] });
        p[3] = alpha;
    }
    let initial = f.d.clone();
    run(&mut f, &knobs(1.1, 2.0, 6.0, 0.01, 1.0)).unwrap();
    assert_eq!(initial, f.d);
}

#[test]
fn identity_rejection_and_workspace_limits() {
    let mut f = Frame {w:2,h:1,d:vec![5.0,-2.0,1.0,0.3, -3.0,1.0,2.0,1.0]};
    let initial = f.d.clone();
    for p in [knobs(0.,0.,2.,0.,1.),knobs(1.,2.,2.,0.,0.)] { run(&mut f,&p).unwrap(); }
    assert_eq!(initial, f.d);
    assert!(run(&mut f,&knobs(9.,0.,2.,0.,1.)).unwrap_err().contains("sigma_x"));
    let mut limits=kimo_core::resource_limits::current(); limits.memory_bytes=0;
    let _limit=kimo_core::resource_limits::install(limits);
    assert!(run(&mut f,&knobs(1.,0.,2.,0.,1.)).unwrap_err().contains("memory"));
    assert_eq!(initial, f.d);
}

#[test]
fn public_fast_box_bridge_keeps_shadows_after_an_hdr_highlight() {
    let mut f = Frame::new(32, 1);
    let dark = 1.0 / 8192.0;
    for p in f.d.chunks_exact_mut(4) { p.copy_from_slice(&[dark,-dark,0.0,1.0]); }
    f.d[0] = 65_504.0;
    let p = [("radius",3.0),("dimensions",1.0),("iterations",1.0),("repeat_edge",1.0)]
        .into_iter().map(|(k,v)| (k.to_owned(),Prop::new(v))).collect();
    effects::apply("fast_box_blur",&p,&Default::default(),&mut f,0.0,0).unwrap();
    assert!(f.d[0] > 1.0);
    for px in f.d[4*4..].chunks_exact(4) { assert_eq!(px, &[dark,-dark,0.0,1.0]); }
}

#[test]
fn one_step_matches_a_dense_two_pixel_soft_coverage_model() {
    // On a two-pixel strip with half-sample reflection and sigma=1, offsets +1,
    // +/-2 and -3 from pixel zero land on pixel one. This gives the entire 2x2 H.
    let taps = [1.0f64, (-0.5f64).exp(), (-2.0f64).exp(), (-4.5f64).exp()];
    let off = (taps[1] + 2.0*taps[2] + taps[3]) / (taps[0] + 2.0*taps[1..].iter().sum::<f64>());
    let h = [[1.0-off,off],[off,1.0-off]];
    let (alpha,y) = ([0.25,1.0],[-3.0f64,5.0]);
    let weighted_resid: [f64;2] = std::array::from_fn(|i| {
        let d = h[i][0]*alpha[0] + h[i][1]*alpha[1];
        alpha[i] * (y[i] - (h[i][0]*alpha[0]*y[0] + h[i][1]*alpha[1]*y[1])/d)
    });
    let mut f=Frame{w:2,h:1,d:vec![-3.,-3.,-3.,0.25,5.,5.,5.,1.]};
    run(&mut f,&knobs(1.,0.,1.,0.2,0.6)).unwrap();
    for i in 0..2 {
        let want = (y[i] + 0.6*(h[i][0]*weighted_resid[0]+h[i][1]*weighted_resid[1])/1.2) as f32;
        assert_eq!(&f.d[i*4..i*4+3], &[want;3]);
        assert_eq!(f.d[i*4+3], alpha[i] as f32);
    }
}

#[test]
fn discovery_and_vfx_graph_use_same_restoration_operator() {
    let mut ss=Session::new();
    let catalog=dispatch(&mut ss,"list_effects",&json!({})).unwrap();
    assert_eq!(catalog.as_array().unwrap().iter().filter(|e| e["kind"]=="psf_deconvolve").count(),1);
    let described=dispatch(&mut ss,"effect_describe",&json!({"kind":"psf_deconvolve"})).unwrap();
    assert_eq!(described["params"].as_array().unwrap().len(),5);
    assert!(described["formula"].as_str().unwrap().contains("linear light"));
    let src=Frame{w:3,h:1,d:vec![1.,1.,1.,1., -2.,-2.,-2.,1., 4.,4.,4.,1.]};
    let mut direct=Frame{w:src.w,h:src.h,d:src.d.clone()};
    run(&mut direct,&knobs(1.,0.,2.,0.1,0.5)).unwrap();
    let mut g=json!({"nodes":[{"id":"restore","type":"effect","inputs":{"source":"__frame__"},
        "params":{"effect_kind":"psf_deconvolve","sigma_x":1.0,"sigma_y":0.0,"iterations":2,"regularization":0.1,"amount":0.5}}],"output":"restore"});
    let via_graph=kimo_core::vfx_graph::run_graph(&g.to_string(),&src,None,0.,0).unwrap();
    assert_eq!(direct.d,via_graph.d);
    g["nodes"][0]["params"]["sigma_z"]=json!(1.0);
    let Err(err)=kimo_core::vfx_graph::run_graph(&g.to_string(),&src,None,0.,0) else { panic!("unknown parameter accepted") };
    assert!(err.contains("sigma_z"), "{err}");
    g["nodes"][0]["params"].as_object_mut().unwrap().remove("sigma_z");
    g["nodes"][0]["params"]["sigma_x"]=json!("wrong type");
    let Err(err)=kimo_core::vfx_graph::run_graph(&g.to_string(),&src,None,0.,0) else { panic!("string parameter accepted") };
    assert!(err.contains("sigma_x"), "{err}");
}

#[test]
fn explicit_color_domain_wrapper_is_honored() {
    let mut f=Frame{w:3,h:1,d:vec![0.05,0.1,0.15,1.,0.4,0.3,0.2,1.,0.95,0.75,0.5,1.]};
    let p=knobs(1.,0.,2.,0.1,0.5);
    let strings=std::collections::BTreeMap::from([
        ("wrapper_working_gamut".into(),"0".into()),("wrapper_gamut".into(),"0".into()),
        ("wrapper_transfer".into(),"1".into()),("wrapper_reference_white".into(),"100".into())
    ]);
    let mut direct=Frame{w:f.w,h:f.h,d:f.d.clone()};
    run(&mut direct,&p).unwrap();
    effects::apply("psf_deconvolve",&p,&strings,&mut f,0.,0).unwrap();
    assert_ne!(direct.d,f.d,"the requested sRGB transfer must not be silently ignored");
    let mut invalid=strings;
    invalid.insert("wrapper_transfer".into(),"999".into());
    let before=f.d.clone();
    assert!(effects::apply("psf_deconvolve",&p,&invalid,&mut f,0.,0).unwrap_err().contains("wrapper_transfer"));
    assert_eq!(before,f.d);
}
