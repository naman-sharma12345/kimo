//! Counting-allocator proof: a retained BVH can make the exact next-stage
//! workspace unavailable at a budget where the ephemeral path still fits.
//! Pressure eviction must restore that admission at the SAME session limit,
//! with unchanged native floating-point rendering.
use kimo_core::{
    effects::Frame,
    guard, resource_limits,
    threed::{scene::Scene, scene_beauty::composite::{self, Sequence}, shadow_catcher::Options},
};
use serde_json::json;
use std::sync::atomic::Ordering::Relaxed;
#[global_allocator]
static A: guard::Counting = guard::Counting;

fn fixture() -> (Scene, Options) {
    let scene = serde_json::from_value(json!({
        "sources":[{"kind":"primitive","primitive":{"kind":"sphere","radius":0.7,"longitude_slices":32,"latitude_slices":20}}],
        "nodes":[{"source":0,"material":0,"world":[[1,0,0,0],[0,1,0,0],[0,0,1,2],[0,0,0,1]]}],
        "materials":[{"albedo":[0.15,0.55,0.3],"metallic":0.25,"roughness":0.45,"base":null,"metal_rough":null,"occlusion":null,"normal":null,"ao_strength":1,"normal_scale":1,"double_sided":false}],
        "lights":[{"kind":"directional","travel_direction":[0.7,0.2,1],"radiance":[2.,1.5,0.8]}],
        "camera":{"eye":[0,0,0],"pan":0,"tilt":0,"roll":0,"sensor_height":1,"focal_length":1,"near":0.1}
    })).unwrap();
    let opts = serde_json::from_value(json!({
        "receiver":{"center":[0,0,4],"normal":[0,0,-1],"u_axis":[1,0,0],"half_size":[10,10]},
        "ambient_irradiance":[0.3,0.4,0.5],"pixel_grid":2
    })).unwrap();
    (scene, opts)
}
fn plate() -> Frame {
    let mut p=Frame::new(17,13);
    for (i,x) in p.d.chunks_exact_mut(4).enumerate() {
        x.copy_from_slice(&[2.,-0.25+i as f32/512.,0.8,1.]);
    }
    p
}
#[test]
fn counted_warm_eviction_reopens_cold_readback_workspace_at_same_budget() {
    let (scene,opts)=fixture();
    let expected=composite::render(&scene,plate(),&opts).unwrap();
    let mut sequence=Sequence::new(scene.clone(),opts.clone()).unwrap();
    let warm=sequence.render(plate(),scene.camera,None).unwrap();
    assert_eq!(expected.frame.d,warm.frame.d);
    // Registered reader charges 32 B/pixel + six nominal RGBA F32 PIZ
    // tiles + offset/work table. Even the clipped 17x13 image has the
    // writer's nominal 256x256 tile, not an image-sized block.
    let required=32*17*13+6*256*256*4*4+24;
    let live=guard::LIVE.load(Relaxed);
    let mut limits=resource_limits::current();
    let saved_limit=limits.memory_bytes;
    limits.memory_bytes=(live+required-4096) as u64;
    assert!(limits.memory_bytes<saved_limit);
    {
        let _scope=resource_limits::install(limits);
        assert!(resource_limits::reserve(64*17*13).is_ok(), "old heuristic would retain");
        let err=resource_limits::reserve(required).unwrap_err();
        assert!(err.starts_with("memory_bytes="));
        assert!(sequence.release_for_workspace(required));
        let cold_live=guard::LIVE.load(Relaxed);
        assert!(live.saturating_sub(cold_live)>4096, "real retained allocations were released");
        // Same exact stage workspace, same session limit. Not a retry with
        // increased limits or an approximation of the registered reader.
        assert_eq!(resource_limits::current().memory_bytes,limits.memory_bytes);
        resource_limits::reserve(required).unwrap();
        // Exercise a real working allocation under the re-opened reservation.
        let mut bytes=Vec::<u8>::with_capacity(required);
        bytes.resize(required,1);
        assert_eq!(bytes.len(),required);
        assert!(guard::LIVE.load(Relaxed) as u64<=limits.memory_bytes);
        drop(bytes);
    }
    let reopened=sequence.render(plate(),scene.camera,None).unwrap();
    assert!(reopened.frame.d.iter().zip(&expected.frame.d).all(|(a,b)|a.to_bits()==b.to_bits()));
    assert_eq!(serde_json::to_value(&reopened.stats).unwrap(),serde_json::to_value(&expected.stats).unwrap());
    let stats=sequence.finish();
    assert_eq!(stats.geometry_compilations,2);
    assert_eq!(stats.memory_evictions,1);
    assert_eq!(stats.geometry_reuses,0);
}
