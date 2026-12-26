//! Admission accounts full-float pictures retained by live graph inputs.
use kimo_core::{commands::{dispatch, Session}, guard, render};
use serde_json::json;

#[test]
fn named_graph_inputs_count_unique_bound_pictures_not_fanout() {
    let mut s = Session::new();
    dispatch(&mut s, "project_set", &json!({"width":1920,"height":1080,"fps":24})).unwrap();
    let mut clips = Vec::new();
    for _ in 0..3 {
        let tr = dispatch(&mut s, "add_track", &json!({})).unwrap()["track_id"].clone();
        let id = dispatch(&mut s, "add_clip", &json!({"track_id":tr,"source_type":"solid","start":0,"duration":1,"color":[0.1,0.2,0.3]})).unwrap()["clip_id"].clone();
        clips.push(id);
    }
    let graph = json!({"nodes":[
        {"id":"input_a","type":"input"},
        {"id":"input_b","type":"input"},
        {"id":"input_c","type":"input"},
        {"id":"left","type":"blend","inputs":{"a":"input_a","b":"input_b"}},
        {"id":"output","type":"blend","inputs":{"a":"left","b":"input_c"}}
    ],"output":"output"});
    dispatch(&mut s, "add_vfx_graph", &json!({
        "clip_id":clips[2],
        "graph":graph,
        "clip_inputs":{"input_a":clips[0],"input_b":clips[0],"input_c":clips[1]},
        "hide_inputs":true
    })).unwrap();
    let buffers = render::frame_buffers(&s.project);
    // Two unique bound pictures plus two live internal graph outputs.
    assert_eq!(buffers, guard::FRAME_BUFFERS_SAFE + 2 + 2);
    let profile = guard::MemProfile {
        budget:4500 << 20, live:512 << 20, available:Some(4500 << 20)
    };
    let ordinary = guard::export_plan_with(&profile, 1920,1080,9,true,guard::FRAME_BUFFERS_SAFE).unwrap().0;
    let bound = guard::export_plan_with(&profile, 1920,1080,9,true,buffers).unwrap().0;
    assert!(bound < ordinary, "bound={bound}, ordinary={ordinary}");
}

#[test]
fn explicit_decode_override_and_feature_length_still_window_are_respected() {
    use std::process::Command;
    let path = std::env::temp_dir().join(format!("kimo-managed-window-{}.png", std::process::id()));
    let made = Command::new("ffmpeg").args(["-v","error","-y","-f","lavfi","-i",
        "color=c=red:s=16x16:d=0.1","-frames:v","1","-threads","1",path.to_str().unwrap()])
        .status().unwrap();
    assert!(made.success());
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }
    let _cleanup = Cleanup(path.clone());
    let mut s = Session::new();
    dispatch(&mut s, "project_set", &json!({"width":1920,"height":1080,"fps":24})).unwrap();
    dispatch(&mut s, "set_color_pipeline", &json!({"settings":{"enabled":true,"working_gamut":0,
        "input_gamut":0,"input_transfer":1,"output_gamut":0,"output_transfer":1}})).unwrap();
    let asset = dispatch(&mut s,"import_media",&json!({"path":path})).unwrap()["asset_id"].clone();
    let track = dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
    let clip = dispatch(&mut s,"add_clip",&json!({"track_id":track,"asset_id":asset,
        "source_type":"media","start":0,"duration":7200})).unwrap()["clip_id"].as_str().unwrap().to_owned();
    let mut cache = render::Cache::new_export();
    cache.decode_budget = Some(1 << 20);
    let err = render::prepare_export_range(&s.project,&mut cache,7199.5,7199.75).unwrap_err();
    assert!(err.contains("cache"), "{err}");
    // 1080p managed decoder admits a single source frame, not the whole
    // requested timeline window. A held still covers any output frame.
    cache.decode_budget = Some(96 << 20);
    render::prepare_export_range(&s.project,&mut cache,7199.5,7199.75).unwrap();
    let f = cache.frames_of(&clip).unwrap();
    assert!(f.still);
    assert_eq!(f.len(),1);
    assert!(f.covers(172788,172794));
}

#[test]
fn managed_dci_float_tiff_can_fit_a_small_canvas_without_linear_resample() {
    use tiff::{encoder::{colortype::RGBA32Float, TiffEncoder}, tags::Tag};
    const W:u32 = 4096;
    const H:u32 = 2160;
    const REQUIRED:usize = W as usize * H as usize * 32;
    // The deterministic budget arithmetic unit test runs on every host.
    // This native TIFF deinterleave requires enough real memory for a
    // DCI-4K source; run it whenever the engine can safely admit that source.
    if kimo_core::guard::limits().mem_bytes.min(kimo_core::guard::BUDGET.load(std::sync::atomic::Ordering::Relaxed)) / 3 < REQUIRED {
        eprintln!("skip actual DCI TIFF decode: configured heap/3 cannot hold a native source");
        return;
    }
    let path = std::env::temp_dir().join(format!("kimo-dci-native-budget-{}.TIF", std::process::id()));
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }
    let _cleanup = Cleanup(path.clone());
    let sample = [-0.25_f32, 1.5, 2.75, 0.5];
    // write_strip in tiff 0.10.3 writes uncompressed bytes. Do not assign a
    // Deflate tag to those bytes. Short strips bound fixture-generation RAM.
    let mut encoder = TiffEncoder::new(std::fs::File::create(&path).unwrap()).unwrap();
    let mut image = encoder.new_image::<RGBA32Float>(W,H).unwrap();
    image.encoder().write_tag(Tag::ExtraSamples,&[2u16][..]).unwrap();
    image.rows_per_strip(16).unwrap();
    while image.next_strip_sample_count() > 0 {
        let count = image.next_strip_sample_count() as usize;
        image.write_strip(&sample.repeat(count / 4)).unwrap();
    }
    image.finish().unwrap();
    drop(encoder);

    let mut s = Session::new();
    dispatch(&mut s, "project_set", &json!({"width":64,"height":36,"fps":24})).unwrap();
    dispatch(&mut s, "set_color_pipeline", &json!({"settings":{"enabled":true,"linear_resample":false,
        "working_gamut":0,"input_gamut":0,"input_transfer":0}})).unwrap();
    let asset = dispatch(&mut s,"import_media",&json!({"path":path})).unwrap()["asset_id"].clone();
    let track = dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
    let clip = dispatch(&mut s,"add_clip",&json!({"track_id":track,"asset_id":asset,
        "source_type":"media","start":0,"duration":1})).unwrap()["clip_id"].as_str().unwrap().to_owned();
    dispatch(&mut s, "set_property", &json!({"clip_id":clip,"property":"fit","value":2})).unwrap();

    // The explicit original cap must still refuse the source before
    // allocating pixels. The automatic cache can admit the native image.
    let mut limited = render::Cache::new();
    limited.decode_budget=Some(256 << 20);
    assert!(render::prepare_at(&s.project,&mut limited,Some(0.0)).unwrap_err().contains("TIFF exceeds float decode budget"));
    let mut cache = render::Cache::new();
    render::prepare_at(&s.project,&mut cache,Some(0.0)).unwrap();
    let frame = cache.frames_of(&clip).unwrap();
    assert!(frame.still && frame.working_linear);
    let pixels = frame.get_float(0).unwrap();
    assert_eq!(pixels.len(),64*36*4);
    for px in pixels.chunks_exact(4) {
        for i in 0..4 { assert!((px[i]-sample[i]).abs()<1e-5,"{px:?}"); }
    }
}
