//! Actual pair export/verify, strict raw import into native STMap effects,
//! independent full raster bilinear/alpha oracle and no-clobber/byte guards.
use exr::prelude::{read_first_rgba_layer_from_file, write_rgba_file};
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    render,
};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
const W: usize = 101;
const H: usize = 67;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-verified-lens-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn call(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn request(path: &Path) -> Value {
    json!({"dest_dir":path,"width":W,"height":H,"certified_radius":1.5,"max_roundtrip_px":0.001,
        "lens":{"focal_px":95.,"cx_px":47.2,"cy_px":35.1,"k1":0.12,"k2":0.025,"p1":0.015,"p2":-0.011}})
}
fn st_exr(path: &Path) -> Vec<[f32; 4]> {
    read_first_rgba_layer_from_file(
        path,
        |res, _| vec![[0f32; 4]; res.width() * res.height()],
        |buf, pos, (r, g, b, a): (f32, f32, f32, f32)| buf[pos.y() * W + pos.x()] = [r, g, b, a],
    )
    .unwrap()
    .layer_data
    .channel_data
    .pixels
}
fn source(path: &Path) -> Frame {
    let mut f = Frame::try_new(W, H).unwrap();
    for y in 0..H {
        for x in 0..W {
            let k = y * W + x;
            let a = match (x / 4 + y / 3) % 5 {
                0 => 0.,
                1 => 0.25,
                2 => 0.5,
                3 => 0.75,
                _ => 1.,
            };
            f.d[k * 4..][..4].copy_from_slice(&[
                x as f32 / 60. - 0.7,
                1.8 + y as f32 / 35.,
                ((x ^ y) % 17) as f32 / 8. - 0.5,
                a,
            ]);
        }
    }
    std::fs::write(path, kimo_core::pixels::encode(&f).unwrap()).unwrap();
    f
}
fn setup(path: &Path) -> (Session, Value) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":W,"height":H,"fps":25,"render_quality":"current"}),
    );
    call(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"input_transfer":0,"input_gamut":0,"working_gamut":0,"tone_map":false,"gamut_compress":false}}),
    );
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let a = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let c=call(&mut s,"add_clip",json!({"track_id":t,"asset_id":a,"source_type":"media","start":0,"duration":1.,"fit":"stretch"}))["clip_id"].clone();
    (s, c)
}
fn frame(s: &mut Session) -> Frame {
    render::prepare_at(&s.project, &mut s.cache, Some(0.)).unwrap();
    render::render_frame_opts(&s.project, 0., &s.cache, true).unwrap()
}
/// Reference integrates associated source samples directly, not the
/// renderer's straight-alpha divide followed by composition.
fn oracle(src: &Frame, st: [f32; 4]) -> [f64; 4] {
    if st[3] == 0. {
        return [0.; 4];
    }
    assert_eq!(st[3], 1.);
    let x = st[0] as f64 * W as f64 - 0.5;
    let y = (1. - st[1] as f64) * H as f64 - 0.5;
    // Normalize the native map's explicit authored center convention.
    // Tiny float storage error at a known integer center is not a subpixel
    // displacement: compare the independently encoded center word.
    let ix = x.round();
    let iy = y.round();
    let x = if ((ix + 0.5) / W as f64) as f32 == st[0] {
        ix
    } else {
        x
    };
    let y = if (1. - (iy + 0.5) / H as f64) as f32 == st[1] {
        iy
    } else {
        y
    };
    let mut q = [0.; 4];
    for j in [y.floor() as isize, y.floor() as isize + 1] {
        for i in [x.floor() as isize, x.floor() as isize + 1] {
            let w = (1. - (x - i as f64).abs()).max(0.) * (1. - (y - j as f64).abs()).max(0.);
            if w == 0. {
                continue;
            }
            assert!(i >= 0 && j >= 0 && i < W as isize && j < H as isize);
            let p = &src.d[((j as usize * W + i as usize) * 4)..][..4];
            for c in 0..3 {
                q[c] += w * f64::from(p[c]) * f64::from(p[3]);
            }
            q[3] += w * f64::from(p[3]);
        }
    }
    q
}
#[test]
fn verified_pair_native_raw_warp_and_reviewed_bundle_relocation_and_tamper_guards() {
    let d = Temp::new();
    let path = d.0.join("pair");
    let mut ss = Session::new();
    let before = serde_json::to_vec(&ss.project).unwrap();
    let undo = ss.undo.len();
    let req = request(&path);
    let export = call(&mut ss, "export_verified_lens_stmap_pair", req.clone());
    let expected = export["manifest_sha256"].clone();
    let verify = |s: &mut Session, p: &Path| {
        call(
            s,
            "verify_lens_stmap_pair",
            json!({"directory":p,"expect_manifest_sha256":expected}),
        )
    };
    let report = verify(&mut ss, &path);
    assert_eq!(report["exact_raw_st_words"], true);
    let source_path = d.0.join("source.kimopx");
    let src = source(&source_path);
    for name in ["undistort", "redistort"] {
        let map_path = path.join(format!("{name}.exr"));
        let uv = st_exr(&map_path);
        let (mut s, c) = setup(&source_path);
        call(
            &mut s,
            "attach_st_map",
            json!({"clip_id":c,"path":map_path,"validity_channel":"A","filter":"bilinear"}),
        );
        let actual = frame(&mut s);
        let mut valid = 0;
        let mut invalid = 0;
        let mut max = 0f64;
        for (i, st) in uv.into_iter().enumerate() {
            assert_eq!(st[2], 0.);
            if st[3] == 1. {
                valid += 1
            } else {
                assert_eq!(st[3], 0.);
                invalid += 1;
            }
            let want = oracle(&src, st);
            for c in 0..4 {
                let e = (f64::from(actual.d[i * 4 + c]) - want[c]).abs();
                max = max.max(e);
                assert!(e < 8e-6, "{name} pixel {i} channel {c} error {e}")
            }
        }
        assert_eq!(
            export["verified_pair"][name]["measure"]["valid_pixels"],
            valid
        );
        assert_eq!(
            export["verified_pair"][name]["measure"]["invalid_pixels"],
            invalid
        );
        eprintln!("native {name} full RGBA raster independent alpha bilinear max {max:e}");
    }
    let relocated = d.0.join("relocated");
    std::fs::create_dir(&relocated).unwrap();
    for name in ["manifest.json", "undistort.exr", "redistort.exr"] {
        std::fs::copy(path.join(name), relocated.join(name)).unwrap();
    }
    assert_eq!(verify(&mut ss, &relocated)["exact_raw_st_words"], true);
    let manifest = path.join("manifest.json");
    let saved = std::fs::read(&manifest).unwrap();
    assert!(dispatch(&mut ss, "export_verified_lens_stmap_pair", &req)
        .unwrap_err()
        .contains("already exists"));
    assert_eq!(std::fs::read(&manifest).unwrap(), saved);
    let map = relocated.join("redistort.exr");
    let mut bytes = std::fs::read(&map).unwrap();
    let mt = std::fs::metadata(&map).unwrap().modified().unwrap();
    let n = bytes.len();
    bytes[n - 5] ^= 1;
    let mut f = std::fs::OpenOptions::new().write(true).open(&map).unwrap();
    f.write_all(&bytes).unwrap();
    f.set_times(std::fs::FileTimes::new().set_modified(mt))
        .unwrap();
    drop(f);
    assert!(dispatch(
        &mut ss,
        "verify_lens_stmap_pair",
        &json!({"directory":relocated,"expect_manifest_sha256":expected})
    )
    .unwrap_err()
    .contains("original bytes"));
    std::fs::copy(path.join("redistort.exr"), &map).unwrap();
    // A new reviewed file and manifest digest cannot bypass the native
    // data-lane profile. Preserve S/T/A but corrupt the reserved B lane.
    let raw = st_exr(&map);
    write_rgba_file(&map, W, H, |x, y| {
        let [r, g, _, a] = raw[y * W + x];
        (r, g, if x == 0 && y == 0 { 1f32 } else { 0f32 }, a)
    })
    .unwrap();
    let changed = std::fs::read(&map).unwrap();
    let mut manifest_value: Value = serde_json::from_slice(&saved).unwrap();
    manifest_value["redistort"]["sha256"] = json!(kimo_core::deps::sha256_hex(&changed));
    manifest_value["redistort"]["bytes"] = json!(changed.len());
    let changed_manifest = serde_json::to_vec(&manifest_value).unwrap();
    std::fs::write(relocated.join("manifest.json"), &changed_manifest).unwrap();
    assert!(dispatch(&mut ss,"verify_lens_stmap_pair",&json!({"directory":relocated,"expect_manifest_sha256":kimo_core::deps::sha256_hex(&changed_manifest)})).unwrap_err().contains("raw ST/blue/validity"));
    std::fs::copy(path.join("redistort.exr"), &map).unwrap();
    // Even a newly reviewed digest cannot admit duplicate manifest fields.
    let text = String::from_utf8(saved.clone()).unwrap().replacen(
        "\"width\": 101,",
        "\"width\": 101, \"width\": 101,",
        1,
    );
    assert_ne!(text.as_bytes(), saved.as_slice());
    std::fs::write(relocated.join("manifest.json"), &text).unwrap();
    assert!(dispatch(&mut ss,"verify_lens_stmap_pair",&json!({"directory":relocated,"expect_manifest_sha256":kimo_core::deps::sha256_hex(text.as_bytes())})).unwrap_err().contains("duplicate field"));
    let fail = d.0.join("refused");
    let mut bad = request(&fail);
    bad["lens"]["k1"] = json!(-1.);
    assert!(dispatch(&mut ss, "export_verified_lens_stmap_pair", &bad)
        .unwrap_err()
        .contains("Jacobian"));
    assert!(!fail.exists());
    assert_eq!(serde_json::to_vec(&ss.project).unwrap(), before);
    assert_eq!(ss.undo.len(), undo);
}
#[test]
fn saved_static_calibration_export_and_animated_or_mismatched_grid_refusal() {
    let d = Temp::new();
    let source_path = d.0.join("source.kimopx");
    source(&source_path);
    let (mut s, c) = setup(&source_path);
    let e=call(&mut s,"add_effect",json!({"clip_id":c,"kind":"lens_undistort","params":{"focal_px":95.,"cx":47.2/W as f64,"cy":35.1/H as f64,"k1":0.12,"k2":0.025,"p1":0.015,"p2":-0.011,"calibration_width":W,"calibration_height":H}}))["effect_id"].clone();
    let p = d.0.join("saved");
    let mut a = request(&p);
    a.as_object_mut().unwrap().remove("lens");
    a["saved_calibration"] = json!({"clip_id":c,"effect_id":e});
    let r = call(&mut s, "export_verified_lens_stmap_pair", a.clone());
    assert_eq!(
        r["verified_pair"]["provenance"]["kind"],
        "saved_calibration"
    );
    assert_eq!(r["source_reverified"], false);
    call(
        &mut s,
        "verify_lens_stmap_pair",
        json!({"directory":p,"expect_manifest_sha256":r["manifest_sha256"]}),
    );
    let mut bad = a.clone();
    bad["dest_dir"] = json!(d.0.join("wrong-aspect"));
    bad["width"] = json!(W + 1);
    assert!(dispatch(&mut s, "export_verified_lens_stmap_pair", &bad)
        .unwrap_err()
        .contains("calibration aspect"));
    call(
        &mut s,
        "set_keyframe",
        json!({"clip_id":c,"effect_id":e,"property":"focal_px","time":0.,"value":95.}),
    );
    bad = a;
    bad["dest_dir"] = json!(d.0.join("animated"));
    assert!(dispatch(&mut s, "export_verified_lens_stmap_pair", &bad)
        .unwrap_err()
        .contains("static saved calibration"));
}
