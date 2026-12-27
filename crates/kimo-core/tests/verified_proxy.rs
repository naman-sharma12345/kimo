//! Actual native lossless registered preview generation, warm-cache use,
//! exact original/proxy pixels and identity refusals; no mocked movie decoder.
#[path = "support/owned_media_temp.rs"]
mod owned_media_temp;
use kimo_core::{
    commands::{dispatch, Session},
    render,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        Self(owned_media_temp::reserve("kimo-verified-proxy"))
    }
    fn p(&self, s: &str) -> PathBuf {
        self.0.join(s)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
const FPS: f64 = 24000. / 1001.;
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn movie(path: &Path, vfr: bool, tags: bool) {
    let mut c = Command::new("ffmpeg");
    c.args([
        "-v",
        "error",
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=96x64:r=24000/1001:d=1.001",
    ]);
    if vfr {
        c.args(["-vf", "select=not(eq(n\\,5))"]);
    }
    c.args([
        "-an",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-crf",
        "18",
        "-g",
        "12",
        "-bf",
        "2",
        "-pix_fmt",
        "yuv420p",
        "-threads:v",
        "1",
        "-enc_time_base",
        "1001:24000",
        "-video_track_timescale",
        "24000",
        "-fps_mode",
        "passthrough",
    ]);
    if tags {
        c.args([
            "-x264-params",
            "colorprim=bt709:transfer=bt709:colormatrix=bt709",
        ]);
        c.args([
            "-color_range",
            "tv",
            "-colorspace",
            "bt709",
            "-color_trc",
            "bt709",
            "-color_primaries",
            "bt709",
            "-chroma_sample_location",
            "left",
        ]);
    }
    let o = c.arg(path).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}
fn setup(p: &Path) -> (Session, String) {
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":96,"height":64,"fps":FPS}),
    );
    let id = op(&mut s, "import_media", json!({"path":p}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let track = op(&mut s, "add_track", json!({}))["track_id"].clone();
    op(
        &mut s,
        "add_clip",
        json!({"track_id":track,"source_type":"media","asset_id":id,"start":0.,"duration":22./FPS}),
    );
    (s, id)
}
fn generation(s: &mut Session, id: &str, proxy: &Path) -> Value {
    op(
        s,
        "proxy_generate_verified",
        json!({"asset_id":id,"path":proxy}),
    )["proxy"]
        .clone()
}
fn changed(path: &Path) -> (Vec<u8>, std::time::SystemTime) {
    let original = fs::read(path).unwrap();
    let mt = fs::metadata(path).unwrap().modified().unwrap();
    let mut bytes = original.clone();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    restore(path, &bytes, mt);
    (original, mt)
}
fn restore(path: &Path, bytes: &[u8], mt: std::time::SystemTime) {
    fs::write(path, bytes).unwrap();
    let f = fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_times(fs::FileTimes::new().set_modified(mt)).unwrap();
    assert_eq!(fs::metadata(path).unwrap().modified().unwrap(), mt);
}

#[test]
fn exact_native_lossless_preview_and_same_stat_refusals() {
    let t = Temp::new();
    let src = t.p("source.mp4");
    movie(&src, false, true);
    let input = fs::read(&src).unwrap();
    let (mut s, id) = setup(&src);
    let p = t.p("verified.mp4");
    let q = generation(&mut s, &id, &p);
    assert_eq!(q["verified_cfr"]["version"], 1);
    assert_eq!(q["frames"], 24);
    assert_eq!(q["fps_num"], 24000);
    assert_eq!(q["fps_den"], 1001);
    assert_eq!(q["width"], 96);
    assert_eq!(q["height"], 64);
    assert_eq!(q["eligible"], true);
    // Native actual entry point writes preview PNGs. Compare all complete
    // frame words and tell whether registered proxy was actually selected.
    op(&mut s, "proxy_set_enabled", json!({"enabled":true}));
    let mut original = render::Cache::new();
    for n in 0..22 {
        let time = n as f64 / FPS;
        let path = t.p(&format!("preview{n:02}.png"));
        let result = op(
            &mut s,
            "render_frame",
            json!({"time":time,"path":path,"inline":"never"}),
        );
        assert_eq!(result["proxy_assets"], json!([id]));
        let actual = render::render_frame(&s.project, time, &s.cache).unwrap();
        render::prepare_range(&s.project, &mut original, time, time).unwrap();
        assert!(original.proxy_assets().is_empty());
        let want = render::render_frame(&s.project, time, &original).unwrap();
        assert_eq!(actual.d, want.d, "record frame {n}");
    }
    assert_eq!(fs::read(&src).unwrap(), input);
    let stale = t.p("must-not-render.png");
    let (bytes, mt) = changed(&src);
    let e = dispatch(
        &mut s,
        "render_frame",
        &json!({"time":0.,"path":stale,"inline":"never"}),
    )
    .unwrap_err();
    assert!(e.contains("original content identity"), "{e}");
    assert!(!stale.exists());
    let q = op(
        &mut s,
        "proxy_validate",
        json!({"deep":false,"asset_id":id}),
    );
    assert_eq!(q["proxies"][0]["status"], "source_changed");
    let preserved = serde_json::to_value(&s.project).unwrap();
    let preserved_proxy = fs::read(&p).unwrap();
    let regenerate = t.p("new-verified-must-not-rebind.mp4");
    let e = dispatch(
        &mut s,
        "proxy_generate_verified",
        &json!({"asset_id":id,"path":regenerate}),
    )
    .unwrap_err();
    assert!(e.contains("prior registered proxy"), "{e}");
    assert_eq!(serde_json::to_value(&s.project).unwrap(), preserved);
    assert_eq!(fs::read(&p).unwrap(), preserved_proxy);
    assert!(!regenerate.exists());
    let legacy = t.p("ordinary-must-not-downgrade.mp4");
    assert!(dispatch(
        &mut s,
        "proxy_generate",
        &json!({"asset_id":id,"path":legacy})
    )
    .unwrap_err()
    .contains("detach"));
    assert!(!legacy.exists());
    restore(&src, &bytes, mt);
    let (proxy_bytes, proxy_mt) = changed(&p);
    let e = dispatch(
        &mut s,
        "render_frame",
        &json!({"time":0.,"path":stale,"inline":"never"}),
    )
    .unwrap_err();
    assert!(e.contains("preview file content identity"), "{e}");
    assert!(!stale.exists());
    // Final native export preparation does not substitute or require that
    // stale preview file. It uses authoritative intact source media.
    let final_dir = t.p("final");
    fs::create_dir(&final_dir).unwrap();
    op(
        &mut s,
        "export_alpha",
        json!({"format":"png16","path":final_dir.join("f_%03d.png"),"start":0.,"end":2./FPS}),
    );
    assert_eq!(fs::read_dir(&final_dir).unwrap().count(), 2);
    restore(&p, &proxy_bytes, proxy_mt);
    op(
        &mut s,
        "render_frame",
        json!({"time":0.,"path":t.p("recovered.png"),"inline":"never"}),
    );
}
#[test]
fn verified_proxy_relink_and_reader_gate_never_guess() {
    let t = Temp::new();
    let src = t.p("source.mp4");
    movie(&src, false, true);
    let (mut s, id) = setup(&src);
    let p = t.p("proxy.mp4");
    generation(&mut s, &id, &p);
    op(&mut s, "proxy_set_enabled", json!({"enabled":true}));
    let moved = t.p("moved.mp4");
    fs::rename(&p, &moved).unwrap();
    let missing = t.p("missing.png");
    assert!(dispatch(
        &mut s,
        "render_frame",
        &json!({"time":0.,"path":missing,"inline":"never"})
    )
    .is_err());
    assert!(!missing.exists());
    let wrong = t.p("wrong.mp4");
    fs::copy(&moved, &wrong).unwrap();
    let _ = changed(&wrong);
    let before = serde_json::to_value(&s.project).unwrap();
    let h = s.undo.len();
    for path in [&wrong, &src] {
        assert!(dispatch(&mut s, "proxy_relink", &json!({"asset_id":id,"path":path})).is_err());
        assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
        assert_eq!(s.undo.len(), h);
    }
    op(&mut s, "proxy_relink", json!({"asset_id":id,"path":moved}));
    op(
        &mut s,
        "render_frame",
        json!({"time":0.,"path":t.p("relocated.png"),"inline":"never"}),
    );
    let saved = t.p("verified.kimo");
    op(&mut s, "save_project", json!({"path":saved}));
    let mut v: Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 20);
    let mut r = Session::new();
    op(&mut r, "load_project", json!({"path":saved}));
    assert_eq!(
        op(
            &mut r,
            "render_frame",
            json!({"time":0.,"path":t.p("reopened.png"),"inline":"never"})
        )["proxy_assets"],
        json!([id])
    );
    v["kimo"]["schema_version"] = json!(19);
    let lowered = t.p("bad.kimo");
    fs::write(&lowered, serde_json::to_vec(&v).unwrap()).unwrap();
    let e = dispatch(&mut r, "load_project", &json!({"path":lowered})).unwrap_err();
    assert!(e.contains("schema_version 20"), "{e}");
}
#[test]
fn bad_clock_unknown_colors_and_registered_output_refused_without_clobber() {
    let t = Temp::new();
    for (name, vfr, tags, why) in [
        ("varying.mp4", true, true, "VFR"),
        ("untagged.mp4", false, false, "SDR"),
    ] {
        let src = t.p(name);
        movie(&src, vfr, tags);
        let (mut s, id) = setup(&src);
        let out = t.p("not-published.mp4");
        let before = serde_json::to_value(&s.project).unwrap();
        let e = dispatch(
            &mut s,
            "proxy_generate_verified",
            &json!({"asset_id":id,"path":out}),
        )
        .unwrap_err();
        assert!(e.contains(why), "{why}: {e}");
        assert!(!out.exists());
        assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
    }
    let src = t.p("good.mp4");
    movie(&src, false, true);
    let (mut s, id) = setup(&src);
    let occupied = t.p("keep.mp4");
    fs::write(&occupied, b"existing file").unwrap();
    assert!(dispatch(
        &mut s,
        "proxy_generate_verified",
        &json!({"asset_id":id,"path":occupied})
    )
    .is_err());
    assert_eq!(fs::read(&occupied).unwrap(), b"existing file");
    let offline = t.p("original-offline.mp4");
    fs::copy(&src, &offline).unwrap();
    op(&mut s, "import_media", json!({"path":offline}));
    fs::remove_file(&offline).unwrap();
    let e = dispatch(
        &mut s,
        "proxy_generate_verified",
        &json!({"asset_id":id,"path":offline}),
    )
    .unwrap_err();
    assert!(e.contains("offline registered"), "{e}");
    assert!(!offline.exists());
    // The strict native original demux whitelist must refuse a reviewed
    // extension alias that would otherwise delegate media bytes elsewhere.
    let disguised = t.p("alias.mp4");
    fs::write(
        &disguised,
        "ffconcat version 1.0\nfile 'good.mp4'\nduration 1.001\n",
    )
    .unwrap();
    let imported = op(&mut s, "import_media", json!({"path":disguised}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let target = t.p("alias-proxy.mp4");
    assert!(dispatch(
        &mut s,
        "proxy_generate_verified",
        &json!({"asset_id":imported,"path":target})
    )
    .is_err());
    assert!(!target.exists());
}

#[test]
fn prior_full_dependency_identity_precedes_verified_encode() {
    let t = Temp::new();
    let src = t.p("reviewed-original.mp4");
    movie(&src, false, true);
    let (mut s, id) = setup(&src);
    let old = fs::read(&src).unwrap();
    let sha = kimo_core::deps::sha256_hex(&old);
    let stored = s.project.assets[&id].path.clone();
    s.project
        .deps
        .get_or_insert_with(std::collections::BTreeMap::new)
        .insert(
            stored.clone(),
            kimo_core::deps::DepRecord {
                kind: "media".into(),
                rel_path: stored,
                abs_hint: src.to_string_lossy().into_owned(),
                size: old.len() as u64,
                sha256: sha,
                hash_mode: "full".into(),
                mtime: 0,
                status: "ok".into(),
            },
        );
    let _ = changed(&src);
    let before = serde_json::to_value(&s.project).unwrap();
    let target = t.p("refused.mp4");
    let e = dispatch(
        &mut s,
        "proxy_generate_verified",
        &json!({"asset_id":id,"path":target}),
    )
    .unwrap_err();
    assert!(e.contains("prior full dependency"), "{e}");
    assert!(!target.exists());
    assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
}

fn raw_native_rgba(path: &Path, ordinal: usize) -> Vec<u8> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-threads", "1", "-i"])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-vf",
            &format!("select=eq(n\\,{ordinal})"),
            "-frames:v",
            "1",
            "-filter_threads",
            "1",
            "-threads:v",
            "1",
            "-fps_mode",
            "passthrough",
            "-pix_fmt",
            "rgba",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout.len(), 96 * 64 * 4);
    out.stdout
}
fn png_rgba(path: &Path) -> Vec<u8> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-threads", "1", "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-pix_fmt", "rgba", "-f", "rawvideo", "-"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}
#[test]
fn verified_vfr_explicit_pts_inventory_gap_boundary_and_ordinary_renderer_bypass() {
    let t = Temp::new();
    let src = t.p("genuine-vfr.mp4");
    movie(&src, true, true);
    let (mut s, id) = setup(&src);
    // Native lookup is independent of the project-rate timeline. A
    // different record clock must not coerce VFR into a CFR proxy.
    op(&mut s, "project_set", json!({"fps":25}));
    let baseline = t.p("ordinary-before.png");
    op(
        &mut s,
        "render_frame",
        json!({"time":0.24,"path":baseline,"inline":"never"}),
    );
    let p = t.p("verified-vfr.mp4");
    let out = op(
        &mut s,
        "proxy_generate_verified_vfr",
        json!({"asset_id":id,"path":p}),
    );
    let q = &out["proxy"];
    assert_eq!(q["verified_vfr"]["version"], 1);
    assert_eq!(q["explicit_native_preview_only"], true);
    assert_eq!(q["eligible"], false);
    assert_eq!(q["verified_vfr"]["source_time_base_num"], 1);
    assert_eq!(q["verified_vfr"]["source_time_base_den"], 24000);
    let ticks: Vec<i64> = (0..24).filter(|n| *n != 5).map(|n| n * 1001).collect();
    assert_eq!(q["verified_vfr"]["presentation_ticks"], json!(ticks));
    assert_eq!(q["verified_vfr"]["exclusive_end_tick"], 24024);
    assert_eq!(
        q["verified_vfr"]["native_yuv420p_frame_sha256"]
            .as_array()
            .unwrap()
            .len(),
        23
    );
    op(&mut s, "proxy_set_enabled", json!({"enabled":true}));
    let ordinary = t.p("ordinary-after.png");
    assert_eq!(
        op(
            &mut s,
            "render_frame",
            json!({"time":0.24,"path":ordinary,"inline":"never"})
        )["proxy_assets"],
        json!([])
    );
    assert_eq!(png_rgba(&ordinary), png_rgba(&baseline));
    // True half-open PTS interval spans the gap left by deleted native
    // nominal frame 5: both ticks inside select ordinal 4, not the next
    // nominal CFR frame. Boundary 6006 selects original ordinal 5.
    for (j, (tick, expect, begin, end)) in [
        (0, 0, 0, 1001),
        (4004, 4, 4004, 6006),
        (5005, 4, 4004, 6006),
        (6005, 4, 4004, 6006),
        (6006, 5, 6006, 7007),
        (24023, 22, 23023, 24024),
    ]
    .into_iter()
    .enumerate()
    {
        let dst = t.p(&format!("native-{j}.png"));
        let got = op(
            &mut s,
            "proxy_preview_verified_vfr",
            json!({"asset_id":id,"source_tick":tick,"path":dst}),
        );
        assert_eq!(got["source_ordinal"], expect);
        assert_eq!(got["source_pts"], begin);
        assert_eq!(got["source_interval_end_exclusive_pts"], end);
        let want = raw_native_rgba(&src, expect);
        assert_eq!(png_rgba(&dst), want);
        assert_eq!(
            got["display_rgba8_sha256"],
            kimo_core::deps::sha256_hex(&want)
        );
        assert_eq!(
            got["original_picture_yuv420p_sha256"],
            q["verified_vfr"]["native_yuv420p_frame_sha256"][expect]
        );
    }
    let ordinal = t.p("native-ordinal4.png");
    let got = op(
        &mut s,
        "proxy_preview_verified_vfr",
        json!({"asset_id":id,"ordinal":4,"path":ordinal}),
    );
    assert_eq!(got["source_pts"], 4004);
    assert_eq!(png_rgba(&ordinal), raw_native_rgba(&src, 4));
    let saved = t.p("native-vfr.kimo");
    op(&mut s, "save_project", json!({"path":saved}));
    let mut v: Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 21);
    let mut r = Session::new();
    op(&mut r, "load_project", json!({"path":saved}));
    assert_eq!(
        op(
            &mut r,
            "proxy_preview_verified_vfr",
            json!({"asset_id":id,"ordinal":22,"path":t.p("reopened.png")})
        )["source_pts"],
        23023
    );
    // Older readers cannot silently reinterpret the explicit VFR proxy as
    // an ordinary stamp-only timeline proxy.
    let mut old = v.clone();
    old["kimo"]["schema_version"] = json!(20);
    let bad = t.p("old-reader.kimo");
    fs::write(&bad, serde_json::to_vec(&old).unwrap()).unwrap();
    assert!(dispatch(&mut r, "load_project", &json!({"path":bad}))
        .unwrap_err()
        .contains("schema_version 21"));
    let mut plausible = v.clone();
    plausible["proxies"]["entries"][&id]["verified_vfr"]["presentation_ticks"][5] = json!(6007);
    let tampered = t.p("plausible-but-wrong-map.kimo");
    fs::write(&tampered, serde_json::to_vec(&plausible).unwrap()).unwrap();
    op(&mut r, "load_project", json!({"path":tampered}));
    let refuse = t.p("map-must-not-render.png");
    let e = dispatch(
        &mut r,
        "proxy_preview_verified_vfr",
        &json!({"asset_id":id,"source_tick":"6006","path":refuse}),
    )
    .unwrap_err();
    assert!(e.contains("packet clock differs"), "{e}");
    assert!(!refuse.exists());
    v["proxies"]["entries"][&id]["verified_vfr"]["presentation_ticks"][5] = json!(4004);
    let bad = t.p("bad-map.kimo");
    fs::write(&bad, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(dispatch(&mut r, "load_project", &json!({"path":bad})).is_err());
}
#[test]
fn verified_vfr_refuses_bad_requests_prior_changed_identity_and_stale_proxy() {
    let t = Temp::new();
    let src = t.p("vfr.mp4");
    movie(&src, true, true);
    let (mut s, id) = setup(&src);
    let p = t.p("verified.mp4");
    op(
        &mut s,
        "proxy_generate_verified_vfr",
        json!({"asset_id":id,"path":p}),
    );
    let reject = t.p("never-write.png");
    for a in [
        json!({"asset_id":id,"source_tick":24024,"path":reject}),
        json!({"asset_id":id,"source_tick":-1,"path":reject}),
        json!({"asset_id":id,"ordinal":23,"path":reject}),
        json!({"asset_id":id,"source_tick":0,"ordinal":0,"path":reject}),
        json!({"asset_id":id,"path":reject}),
    ] {
        assert!(dispatch(&mut s, "proxy_preview_verified_vfr", &a).is_err());
        assert!(!reject.exists());
    }
    op(
        &mut s,
        "proxy_preview_verified_vfr",
        json!({"asset_id":id,"ordinal":4,"path":t.p("warm.png")}),
    );
    let (original, stamp) = changed(&src);
    let before = serde_json::to_value(&s.project).unwrap();
    let e = dispatch(
        &mut s,
        "proxy_preview_verified_vfr",
        &json!({"asset_id":id,"ordinal":4,"path":reject}),
    )
    .unwrap_err();
    assert!(e.contains("original content identity"), "{e}");
    assert!(!reject.exists());
    let new = t.p("bad-regenerate.mp4");
    assert!(dispatch(
        &mut s,
        "proxy_generate_verified_vfr",
        &json!({"asset_id":id,"path":new})
    )
    .unwrap_err()
    .contains("prior registered proxy"));
    assert!(!new.exists());
    assert_eq!(before, serde_json::to_value(&s.project).unwrap());
    restore(&src, &original, stamp);
    let (proxy_bytes, mt) = changed(&p);
    assert!(dispatch(
        &mut s,
        "proxy_preview_verified_vfr",
        &json!({"asset_id":id,"ordinal":4,"path":reject})
    )
    .unwrap_err()
    .contains("preview file content identity"));
    assert!(!reject.exists());
    // Final render doesn't consult a mutated explicit native VFR proxy.
    let dir = t.p("final");
    fs::create_dir(&dir).unwrap();
    op(
        &mut s,
        "export_alpha",
        json!({"format":"png16","path":dir.join("f_%03d.png"),"start":0.,"end":2./FPS}),
    );
    assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
    restore(&p, &proxy_bytes, mt);
    let moved = t.p("renamed.mp4");
    fs::rename(&p, &moved).unwrap();
    op(&mut s, "proxy_relink", json!({"asset_id":id,"path":moved}));
    op(
        &mut s,
        "proxy_preview_verified_vfr",
        json!({"asset_id":id,"source_tick":5005,"path":t.p("relocated.png")}),
    );
    let cfr = t.p("cfr.mp4");
    movie(&cfr, false, true);
    let (mut c, id2) = setup(&cfr);
    let no = t.p("no-vfr.mp4");
    let e = dispatch(
        &mut c,
        "proxy_generate_verified_vfr",
        &json!({"asset_id":id2,"path":no}),
    )
    .unwrap_err();
    assert!(e.contains("genuine irregular"), "{e}");
    assert!(!no.exists());
}
