//! Real transparent managed timeline, signed/HDR source, fractional cadence,
//! lossless PIZ files and directory publication. Independent OVER oracle.
use exr::prelude::*;
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    pixels, proxy, render,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
const W: usize = 260;
const H: usize = 258;
const FPS: f64 = 24000. / 1001.;
struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo float sequence {}-{stamp}-{}",
                std::process::id(),
                SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("fixture directory: {e}"),
            }
        }
    }
    fn path(&self, s: &str) -> PathBuf {
        self.0.join(s)
    }
    fn no_stage(&self) {
        assert!(std::fs::read_dir(&self.0).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".kimo-float-exr-")));
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn call(s: &mut Session, name: &str, a: Value) -> Value {
    dispatch(s, name, &a).unwrap_or_else(|e| panic!("{name}: {e}"))
}
fn session() -> Session {
    let mut s = Session::new();
    call(
        &mut s,
        "new_project",
        json!({"width":W,"height":H,"fps":FPS,"render_quality":"current"}),
    );
    call(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"working_gamut":0,"input_gamut":0,"input_transfer":0,"output_transfer":1,"tone_map":true,"gamut_compress":true}}),
    );
    s
}
fn back(x: usize, y: usize) -> [f32; 4] {
    [
        (x % 17) as f32 / 4. - 1.,
        3. + (y % 13) as f32 / 8.,
        0.5,
        ((x + y) % 4) as f32 / 4.,
    ]
}
fn front(x: usize, y: usize) -> [f32; 4] {
    [
        8.,
        -0.25,
        (y % 9) as f32 / 4.,
        if x % 3 == 0 { 0.5 } else { 0. },
    ]
}
fn picture(path: &Path, pattern: fn(usize, usize) -> [f32; 4]) {
    let f = Frame {
        w: W,
        h: H,
        d: (0..H)
            .flat_map(|y| (0..W).flat_map(move |x| pattern(x, y)))
            .collect(),
    };
    std::fs::write(path, pixels::encode(&f).unwrap()).unwrap();
}
fn media(s: &mut Session, path: &Path, start: usize, duration: usize) -> String {
    let asset = call(s, "import_media", json!({"path":path}))["asset_id"].clone();
    let track = call(s, "add_track", json!({}))["track_id"].clone();
    call(s,"add_clip",json!({"track_id":track,"source_type":"media","asset_id":asset,"start":start as f64/FPS,"duration":duration as f64/FPS}))["clip_id"].as_str().unwrap().into()
}
fn actual(path: &Path) -> Vec<[f32; 4]> {
    read_first_rgba_layer_from_file(
        path,
        |dim, _| vec![[0.; 4]; dim.width() * dim.height()],
        |v, pos, (r, g, b, a): (f32, f32, f32, f32)| v[pos.y() * W + pos.x()] = [r, g, b, a],
    )
    .unwrap()
    .layer_data
    .channel_data
    .pixels
}
fn expected(x: usize, y: usize, i: usize) -> [f32; 4] {
    let b = back(x, y);
    let f = if i == 3 { front(x, y) } else { [0.; 4] };
    let a = f[3] + b[3] * (1. - f[3]);
    std::array::from_fn(|j| {
        if j == 3 {
            a
        } else {
            f[j] * f[3] + b[j] * b[3] * (1. - f[3])
        }
    })
}
fn assert_header(path: &Path, alpha: &str, index: usize) {
    let m = MetaData::read_from_file(path, true).unwrap();
    assert_eq!(m.headers.len(), 1);
    let h = &m.headers[0];
    assert_eq!(h.layer_size, Vec2(W, H));
    assert_eq!(h.compression, Compression::PIZ);
    assert!(!h.deep);
    assert!(h
        .channels
        .list
        .iter()
        .all(|c| c.sample_type == SampleType::F32));
    assert_eq!(h.channels.list.len(), 4);
    assert_eq!(h.own_attributes.white_luminance, Some(100.));
    let get = |name: &str| {
        h.own_attributes
            .other
            .get(&Text::from(name))
            .or_else(|| h.shared_attributes.other.get(&Text::from(name)))
            .unwrap()
    };
    assert_eq!(
        get("kimoAlphaMode"),
        &AttributeValue::Text(Text::from(alpha))
    );
    assert_eq!(get("kimoTimelineFrame"), &AttributeValue::I32(index as i32));
    assert_eq!(
        get("kimoTimelineSeconds"),
        &AttributeValue::F64(index as f64 / FPS)
    );
    assert_eq!(get("kimoProjectFps"), &AttributeValue::F64(FPS));
    let c = h.shared_attributes.chromaticities.as_ref().unwrap();
    assert!((c.red.x() - 0.64).abs() < 1e-6);
}
fn export(s: &mut Session, dir: &Path, alpha: &str) -> Value {
    call(
        s,
        "export_scene_linear_exr_sequence",
        json!({"dest_dir":dir,"start_frame":2,"frame_count":3,"alpha_mode":alpha}),
    )
}
#[test]
#[cfg(any(windows, target_os = "linux"))]
fn exact_multitile_transparent_hdr_sequence_and_clock_in_both_alpha_modes() {
    let d = Dir::new();
    let bp = d.path("back.kimopx");
    let fp = d.path("front.kimopx");
    picture(&bp, back);
    picture(&fp, front);
    let mut s = session();
    media(&mut s, &bp, 0, 10);
    media(&mut s, &fp, 3, 1);
    let before = serde_json::to_value(&s.project).unwrap();
    for alpha in ["associated", "straight"] {
        let dest = d.path(alpha);
        let report = export(&mut s, &dest, alpha);
        assert_eq!(report["frame_count"], 3);
        assert_eq!(report["alpha_mode"], alpha);
        assert_eq!(report["output_transform_applied"], false);
        let manifest_path = dest.join("manifest.json");
        let manifest: Value =
            serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
        assert_eq!(
            report["manifest_sha256"],
            proxy::fingerprint(&manifest_path).unwrap().sha256
        );
        assert_eq!(manifest["fps"], FPS);
        assert_eq!(manifest["sample_type"], "FLOAT32");
        assert_eq!(manifest["transparent_canvas"], true);
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 4);
        for i in 2..5 {
            let file = dest.join(format!("frame_{i:08}.exr"));
            assert_header(&file, alpha, i);
            let record = &manifest["frames"][i - 2];
            assert_eq!(record["frame"], i);
            assert_eq!(record["time_seconds"], i as f64 / FPS);
            let hash = proxy::fingerprint(&file).unwrap();
            assert_eq!(record["sha256"], hash.sha256);
            assert_eq!(record["bytes"], hash.stamp.bytes);
            let mut exact = render::Cache::new_export();
            render::prepare_at(&s.project, &mut exact, Some(i as f64 / FPS)).unwrap();
            let native =
                render::render_frame_opts(&s.project, i as f64 / FPS, &exact, true).unwrap();
            let data = actual(&file);
            assert_eq!(data.len(), W * H);
            for y in 0..H {
                for x in 0..W {
                    let o = y * W + x;
                    let e = expected(x, y, i);
                    let px = data[o];
                    assert_eq!(px[3], e[3]);
                    let rounded = if alpha == "associated" {
                        e
                    } else if e[3] == 0. {
                        [0.; 4]
                    } else {
                        [e[0] / e[3], e[1] / e[3], e[2] / e[3], e[3]]
                    };
                    for j in 0..4 {
                        assert!(
                            (px[j] - rounded[j]).abs() < 3e-6,
                            "{alpha} {i} ({x},{y}) {j}: {} != {}",
                            px[j],
                            rounded[j]
                        );
                    }
                    if alpha == "associated" {
                        for j in 0..4 {
                            assert_eq!(
                                px[j].to_bits(),
                                native.d[o * 4 + j].to_bits(),
                                "associated storage changed actual compositor bits"
                            );
                        }
                    }
                }
            }
            assert!(data.iter().any(|p| p[3] == 0.));
            assert!(data.iter().any(|p| p[0] < 0. || p[1] < 0.));
            assert!(data.iter().any(|p| p[0] > 1. || p[1] > 1.));
        }
        assert!(dispatch(
            &mut s,
            "export_scene_linear_exr_sequence",
            &json!({"dest_dir":dest,"start_frame":2,"frame_count":1,"alpha_mode":alpha})
        )
        .is_err());
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 4);
        // Re-import the actual tagged original EXR without preprocessing.
        // The fixed native still decoder unassociates only declared RGB;
        // rendering it over a clear canvas must recover associated light.
        let mut reopened = session();
        media(&mut reopened, &dest.join("frame_00000002.exr"), 0, 2);
        render::prepare_at(&reopened.project, &mut reopened.cache, Some(0.)).unwrap();
        let result =
            render::render_frame_opts(&reopened.project, 0., &reopened.cache, true).unwrap();
        for y in 0..H {
            for x in 0..W {
                let e = expected(x, y, 2);
                let pos = (y * W + x) * 4;
                for j in 0..4 {
                    assert!(
                        (result.d[pos + j] - e[j]).abs() < 3e-6,
                        "direct reimport {alpha} {x},{y},{j}"
                    );
                }
            }
        }
        d.no_stage();
    }
    assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
    // Historical ordinary float export stays the opaque background route.
    let opaque = d.path("old-opaque.exr");
    call(
        &mut s,
        "render_float_exr",
        json!({"time":2./FPS,"path":opaque}),
    );
    assert!(actual(&opaque).iter().all(|p| p[3] == 1.));
}
#[test]
#[cfg(any(windows, target_os = "linux"))]
fn late_decode_failure_removes_stage_and_never_creates_destination() {
    let d = Dir::new();
    let bp = d.path("back.kimopx");
    let fp = d.path("late.kimopx");
    picture(&bp, back);
    picture(&fp, front);
    let mut s = session();
    media(&mut s, &bp, 0, 10);
    media(&mut s, &fp, 3, 1);
    std::fs::write(&fp, b"malformed late source").unwrap();
    let mut cache = render::Cache::new_export();
    render::prepare_at(&s.project, &mut cache, Some(2. / FPS)).unwrap();
    assert!(render::render_frame_opts(&s.project, 2. / FPS, &cache, true).is_ok());
    assert!(render::prepare_at(&s.project, &mut cache, Some(3. / FPS)).is_err());
    let dest = d.path("failed");
    let err = dispatch(
        &mut s,
        "export_scene_linear_exr_sequence",
        &json!({"dest_dir":dest,"start_frame":2,"frame_count":3,"alpha_mode":"associated"}),
    )
    .unwrap_err();
    assert!(
        err.contains("KIMOPX01") || err.contains("pixel") || err.contains("media"),
        "{err}"
    );
    assert!(!dest.exists());
    d.no_stage();
}
#[test]
fn range_and_working_domain_refuse_before_any_stage() {
    let d = Dir::new();
    let bp = d.path("back.kimopx");
    picture(&bp, back);
    let mut s = session();
    media(&mut s, &bp, 0, 10);
    let dest = d.path("never");
    let args = json!({"dest_dir":dest,"start_frame":2,"frame_count":3,"alpha_mode":"associated"});
    for (key, value) in [
        ("start_frame", json!(10)),
        ("start_frame", json!(2.5)),
        ("frame_count", json!(0)),
        ("frame_count", json!(4097)),
        ("alpha_mode", json!("unknown")),
    ] {
        let mut a = args.clone();
        a[key] = value;
        assert!(dispatch(&mut s, "export_scene_linear_exr_sequence", &a).is_err());
        assert!(!dest.exists());
        d.no_stage();
    }
    call(&mut s, "project_set", json!({"render_quality":"legacy"}));
    assert!(dispatch(&mut s, "export_scene_linear_exr_sequence", &args).is_err());
    assert!(!dest.exists());
    d.no_stage();
}
