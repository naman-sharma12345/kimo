//! Pixel invariants for current-quality emitters and fractured footage.
use kimo_core::{
    effects::Frame,
    model::Transition,
    particles::{self, Emitter},
    quality, transitions,
};
use serde_json::{json, Value};

fn emit(config: Value, t: f64) -> Frame {
    let _scope = quality::enter(true, 108);
    let mut f = Frame::new(192, 108);
    let e: Emitter = serde_json::from_value(config).unwrap();
    particles::render_fps(&e, &mut f, t, 24.);
    f
}

#[test]
fn all_presets_are_visible_animated_and_seekable() {
    for name in "fire sparks snow rain smoke dust confetti fireflies bokeh magic_dust explosion bubbles foam card_dance".split_whitespace(){
        let cfg=particles::preset(name).unwrap();
        let a=emit(cfg.clone(),0.53);
        let b=emit(cfg.clone(),0.68);
        assert!(a.d.iter().all(|v| v.is_finite()),"{name}");
        assert!(a.d.chunks_exact(4).all(|p| (0.0..=1.).contains(&p[3])),"{name}");
        let coverage:f32=a.d.chunks_exact(4).map(|p|p[3]).sum();
        assert!(coverage>2.,"{name}: {coverage}");
        assert_ne!(a.d,b.d,"{name} is stationary");
        assert_eq!(a.d,emit(cfg,0.53).d,"{name} changed after seeking");
    }
}

#[test]
fn blast_releases_once_and_the_birth_window_can_be_overridden() {
    let mut cfg = particles::preset("explosion").unwrap();
    let energy = |t, cfg: Value| {
        emit(cfg, t)
            .d
            .chunks_exact(4)
            .map(|p| p[0] * p[3])
            .sum::<f32>()
    };
    assert!(energy(0.18, cfg.clone()) > energy(1.7, cfg.clone()));
    assert_eq!(energy(2.5, cfg.clone()), 0.);
    cfg["emit_duration"] = Value::Null;
    assert!(energy(2.5, cfg) > 1.);
}

#[test]
fn a_single_fast_drop_has_a_continuous_tail() {
    let cfg = json!({"rate":1,"speed":4500,"spread":0,"angle":0,"x":0.25,"size0":10,"size1":10,"alpha1":1,"sprite":"streak","trail":4});
    let f = emit(cfg, 0.15);
    let row: Vec<_> =
        f.d.chunks_exact(4)
            .skip(54 * 192)
            .take(192)
            .map(|p| p[3])
            .collect();
    assert!(
        row[85..114].iter().all(|v| *v > 0.005),
        "isolated trail samples"
    );
    assert_eq!(row[124], 0., "the drop should only trail behind its head");
}

#[test]
fn translucent_overlap_preserves_pigment_and_shutter_coverage() {
    let cfg = json!({"sprite":"hard","rate":30,"speed":0,"size0":45,"size1":45,"alpha0":0.3,"alpha1":0.3,"color0":[0.35,0.5,0.8],"color1":[0.35,0.5,0.8],"shutter_deg":180,"blur_samples":5});
    let f = emit(cfg, 1.);
    let center = &f.d[(54 * 192 + 96) * 4..];
    assert!(center[3] > 0.99 && center[3] <= 1.);
    for (j, expected) in [0.35, 0.5, 0.8].iter().enumerate() {
        assert!(
            (center[j] - expected).abs() < 1e-5,
            "{center:?}",
            center = &center[..4]
        );
    }
}

#[test]
fn shattering_moves_texture_outside_its_original_region_without_filling_empty_alpha() {
    let (w, h) = (168, 100);
    let _scope = quality::enter(true, h);
    let empty = Frame::new(w, h);
    let mut plate = Frame::new(w, h);
    for y in 30..70 {
        for x in 64..104 {
            let p = &mut plate.d[(y * w + x) * 4..];
            p[0] = 1.;
            p[3] = 1.;
        }
    }
    for kind in ["shatter", "shatter_cells"] {
        let tr = Transition {
            kind: kind.into(),
            duration: 1.,
            ease: "linear".into(),
            softness: 0.08,
            angle: 0.,
            color: [0.; 3],
            intensity: 1.,
            count: 9.,
            seed: 31,
            spec: None,
        };
        let compose = transitions::plan(&tr, 0.55, w, h).compose.unwrap();
        assert!(compose(&empty, &empty).d.iter().all(|v| *v == 0.));
        let f = compose(&plate, &empty);
        let travelled =
            f.d.chunks_exact(4)
                .enumerate()
                .filter(|(i, p)| plate.d[4 * i + 3] == 0. && p[0] > 0.2 && p[3] > 0.3)
                .count();
        assert!(travelled > 50, "{kind} is only dissolving: {travelled}");
    }
}
