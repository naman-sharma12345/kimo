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
    movie_variant(path, vfr, tags, false, false, false)
}
fn movie_variant(
    path: &Path,
    vfr: bool,
    tags: bool,
    flip: bool,
    alternate_color: bool,
    alternate_raster: bool,
) {
    let mut c = Command::new("ffmpeg");
    c.args([
        "-v",
        "error",
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        if alternate_raster {
            "testsrc2=s=128x64:r=24000/1001:d=1.001"
        } else {
            "testsrc2=s=96x64:r=24000/1001:d=1.001"
        },
    ]);
    match (vfr, flip) {
        (true, true) => {
            c.args(["-vf", "select=not(eq(n\\,5)),hflip"]);
        }
        (true, false) => {
            c.args(["-vf", "select=not(eq(n\\,5))"]);
        }
        (false, true) => {
            c.args(["-vf", "hflip"]);
        }
        _ => {}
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
        let color = if alternate_color {
            "smpte170m"
        } else {
            "bt709"
        };
        c.args([
            "-x264-params",
            &format!("colorprim={color}:transfer={color}:colormatrix={color}"),
        ]);
        c.args([
            "-color_range",
            "tv",
            "-colorspace",
            color,
            "-color_trc",
            color,
            "-color_primaries",
            color,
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

const RECORD_FPS: f64 = 30000. / 1001.;
fn clip_record_seconds(n: i64) -> f64 {
    n as f64 * 1001. / 30000.
}
fn vfr_clip_setup(t: &Temp) -> (Session, String, String, PathBuf, PathBuf) {
    let original = t.p("native-vfr.mp4");
    movie(&original, true, true);
    let (mut s, id) = setup(&original);
    let clip = s.project.tracks[0].clips[0].id.clone();
    op(&mut s, "project_set", json!({"fps":RECORD_FPS}));
    op(
        &mut s,
        "move_clip",
        json!({"clip_id":clip,"start":clip_record_seconds(120)}),
    );
    op(
        &mut s,
        "trim_clip",
        json!({"clip_id":clip,"in_point":2002./24000.,"duration":clip_record_seconds(20)}),
    );
    let proxy = t.p("verified-vfr.mp4");
    op(
        &mut s,
        "proxy_generate_verified_vfr",
        json!({"asset_id":id,"path":proxy}),
    );
    (s, id, clip, original, proxy)
}
#[test]
fn verified_vfr_clip_projects_exact_mixed_rate_half_open_native_gap() {
    let t = Temp::new();
    let (mut s, id, clip, original, _) = vfr_clip_setup(&t);
    let before = serde_json::to_value(&s.project).unwrap();
    // The real source clock is 1/24000. The record interval is 1001/30000s,
    // i.e. 4004/5 source ticks: not an integer and not a nominal source
    // frame. The removed original frame 5 makes 4004..6006 one held picture.
    for (rf, ordinal, numerator, denominator, tick_floor) in [
        (120, 2, "2002", "1", 2002),
        (122, 3, "18018", "5", 3603),
        (123, 4, "22022", "5", 4404),
        (124, 4, "26026", "5", 5205),
        (125, 5, "6006", "1", 6006),
        (126, 5, "34034", "5", 6806),
        (139, 16, "86086", "5", 17217),
    ] {
        let out = t.p(&format!("record-{rf}.png"));
        let r = op(
            &mut s,
            "proxy_preview_verified_vfr_clip",
            json!({"clip_id":clip,"record_frame":rf,"path":out}),
        );
        assert_eq!(r["asset_id"], id);
        assert_eq!(r["clip_id"], clip);
        assert_eq!(r["record_rate_num"], 30000);
        assert_eq!(r["record_rate_den"], 1001);
        assert_eq!(r["clip_record_in_frame"], 120);
        assert_eq!(r["clip_record_out_exclusive_frame"], 140);
        assert_eq!(r["clip_source_in_tick"], 2002);
        assert_eq!(r["clip_source_out_tick_num"], "18018");
        assert_eq!(r["clip_source_out_tick_den"], "1");
        assert_eq!(r["source_query_tick_num"], numerator);
        assert_eq!(r["source_query_tick_den"], denominator);
        assert_eq!(r["source_query_tick_floor"], tick_floor);
        assert_eq!(r["source_ordinal"], ordinal);
        assert_eq!(r["source_monitor_only"], true);
        assert_eq!(r["timeline_proxy_substitution"], false);
        let want = raw_native_rgba(&original, ordinal);
        assert_eq!(png_rgba(&out), want);
        assert_eq!(
            r["display_rgba8_sha256"],
            kimo_core::deps::sha256_hex(&want)
        );
    }
    assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
    // An edited in-point yields exactly 6005.8 ticks at record 121. Rounding
    // to the nearest tick selects the wrong picture; the half-open hold is
    // ordinal 4. Save/reopen does not change the rational receipt.
    op(
        &mut s,
        "trim_clip",
        json!({"clip_id":clip,"in_point":5205./24000.,"duration":clip_record_seconds(10)}),
    );
    let save = t.p("mixed-rate-trim.kimo");
    op(&mut s, "save_project", json!({"path":save}));
    let mut r = Session::new();
    op(&mut r, "load_project", json!({"path":save}));
    let dst = t.p("just-before-native-boundary.png");
    let got = op(
        &mut r,
        "proxy_preview_verified_vfr_clip",
        json!({"clip_id":clip,"record_frame":121,"path":dst}),
    );
    assert_eq!(got["source_query_tick_num"], "30029");
    assert_eq!(got["source_query_tick_den"], "5");
    assert_eq!(got["source_query_tick_floor"], 6005);
    assert_eq!(got["source_ordinal"], 4);
    assert_eq!(png_rgba(&dst), raw_native_rgba(&original, 4));
    // Ordinary project-rate render still uses originals, even when the
    // explicit monitor is available and ordinary proxies are enabled.
    op(&mut r, "proxy_set_enabled", json!({"enabled":true}));
    let ordinary = op(
        &mut r,
        "render_frame",
        json!({"time":clip_record_seconds(121),"path":t.p("ordinary.png"),"inline":"never"}),
    );
    assert_eq!(ordinary["proxy_assets"], json!([]));
}

#[test]
fn verified_vfr_clip_refuses_ambiguous_authored_timing_transforms_and_stale_files() {
    let t = Temp::new();
    let (mut s, _id, clip, original, proxy) = vfr_clip_setup(&t);
    let clean = s.project.clone();
    let refused = t.p("refused.png");
    let deny = |s: &mut Session, rf: Value, why: &str| {
        let before = serde_json::to_value(&s.project).unwrap();
        let e = dispatch(
            s,
            "proxy_preview_verified_vfr_clip",
            &json!({"clip_id":clip,"record_frame":rf,"path":refused}),
        )
        .unwrap_err();
        assert!(e.contains(why), "expected {why}: {e}");
        assert!(!refused.exists());
        assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
    };
    for rf in [json!(119), json!(140)] {
        deny(&mut s, rf, "half-open record extent");
    }
    for rf in [
        json!(-1),
        json!(121.5),
        json!("121"),
        json!("2147483648"),
        json!(true),
    ] {
        deny(&mut s, rf, "exact nonnegative");
    }
    // The shared numeric input sandbox runs before the command-specific
    // record-frame bound. The default sandbox refuses this oversized
    // numeric argument directly; a deliberately widened sandbox still
    // reaches and must refuse it at the command's own bound.
    let why = if kimo_core::guard::limits().max_num < 2147483648. {
        "outside the allowed range"
    } else {
        "exact nonnegative"
    };
    deny(&mut s, json!(2147483648i64), why);
    s.project.find_clip_mut(&clip).unwrap().start += 0.001;
    deny(&mut s, json!(121), "record start");
    s.project = clean.clone();
    s.project.find_clip_mut(&clip).unwrap().duration += 0.001;
    deny(&mut s, json!(121), "record duration");
    s.project = clean.clone();
    s.project.find_clip_mut(&clip).unwrap().in_point += 0.5 / 24000.;
    deny(&mut s, json!(121), "source in");
    s.project = clean.clone();
    // Requested picture itself is in range, but the complete authored
    // exclusive trim is not: never quietly clip an invalid editorial edit.
    s.project.find_clip_mut(&clip).unwrap().in_point = 23023. / 24000.;
    deny(&mut s, json!(120), "complete source trim");
    s.project = clean.clone();
    s.project.find_clip_mut(&clip).unwrap().speed = 1.01;
    deny(&mut s, json!(121), "plain forward");
    s.project = clean.clone();
    s.project.find_clip_mut(&clip).unwrap().time_mode = kimo_core::model::TimeMode::Reverse;
    deny(&mut s, json!(121), "plain forward");
    s.project = clean.clone();
    s.project
        .find_clip_mut(&clip)
        .unwrap()
        .props
        .get_mut("x")
        .unwrap()
        .base = 1.;
    deny(&mut s, json!(121), "plain forward");
    s.project = clean.clone();
    s.project.tracks[0].muted = true;
    deny(&mut s, json!(121), "inactive");
    s.project = clean.clone();
    // The old multicam record predates generated_ids; track identity alone
    // still prevents treating its synthesized cuts like flattened media.
    s.project.editorial.multicams.insert(
        "legacy".into(),
        kimo_core::editorial::Multicam {
            grid_fps: None,
            generated_ids: Default::default(),
            generated_digest: None,
            track_id: clean.tracks[0].id.clone(),
            angles: vec![],
            switches: vec![],
            audio_angle: 0,
            native_audio_angles: vec![],
            retained_camera_availability: false,
            start: 0.,
            duration: 1.,
        },
    );
    deny(&mut s, json!(121), "unflattened multicam");
    s.project = clean.clone();
    s.project.fps = 29.97;
    deny(&mut s, json!(121), "exact");
    s.project = clean.clone();
    s.project.color_pipeline.enabled = true;
    deny(&mut s, json!(121), "managed color");
    s.project = clean.clone();
    s.project.frame_blend_conform = true;
    deny(&mut s, json!(121), "frame interpolation");
    s.project = clean.clone();
    let (bytes, mt) = changed(&original);
    deny(&mut s, json!(121), "original content identity");
    restore(&original, &bytes, mt);
    let (bytes, mt) = changed(&proxy);
    deny(&mut s, json!(121), "preview file content identity");
    restore(&proxy, &bytes, mt);
    fs::write(&refused, b"retain me").unwrap();
    let e = dispatch(
        &mut s,
        "proxy_preview_verified_vfr_clip",
        &json!({"clip_id":clip,"record_frame":121,"path":refused}),
    )
    .unwrap_err();
    assert!(e.contains("no overwrite"), "{e}");
    assert_eq!(fs::read(refused).unwrap(), b"retain me");
}

fn native_yuv(path: &Path) -> Vec<u8> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-threads", "1", "-i"])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "rawvideo",
            "-threads:v",
            "1",
            "-fps_mode",
            "passthrough",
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
    out.stdout
}
fn vfr_track_setup(
    t: &Temp,
) -> (
    Session,
    String,
    String,
    String,
    String,
    PathBuf,
    PathBuf,
    PathBuf,
    PathBuf,
) {
    let (mut s, id, a, first, proxy_a) = vfr_clip_setup(t);
    let tr = s.project.tracks[0].id.clone();
    let second = t.p("second-vfr.mp4");
    movie_variant(&second, true, true, true, false, false);
    let id_b = op(&mut s, "import_media", json!({"path":second}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let b=op(&mut s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":id_b,"start":clip_record_seconds(140),"duration":clip_record_seconds(8),"in_point":5205./24000.}))["clip_id"].as_str().unwrap().to_owned();
    let proxy_b = t.p("second-proxy.mp4");
    op(
        &mut s,
        "proxy_generate_verified_vfr",
        json!({"asset_id":id_b,"path":proxy_b}),
    );
    (s, tr, a, b, id, first, second, proxy_a, proxy_b)
}
#[test]
fn verified_vfr_track_draft_exact_record_movie_across_two_sources_and_gap_holds() {
    let t = Temp::new();
    let (mut s, tr, a, b, _, first, second, _, _) = vfr_track_setup(&t);
    let before = serde_json::to_value(&s.project).unwrap();
    let f0 = 123i64;
    let f1 = 148i64;
    let out = t.p("draft.mp4");
    let r = op(
        &mut s,
        "proxy_preview_verified_vfr_track",
        json!({"track_id":tr,"record_in_frame":f0,"record_out_exclusive_frame":f1,"path":out}),
    );
    assert_eq!(r["frames"], 25);
    assert_eq!(r["record_rate_num"], 30000);
    assert_eq!(r["record_rate_den"], 1001);
    assert_eq!(r["draft_only"], true);
    assert_eq!(r["source_monitor_only"], true);
    assert_eq!(r["timeline_proxy_substitution"], false);
    assert_eq!(r["audio"], false);
    let sa = native_yuv(&first);
    let sb = native_yuv(&second);
    let count = 96 * 64 * 3 / 2;
    assert_eq!(sa.len(), 23 * count);
    assert_eq!(sb.len(), 23 * count);
    assert_ne!(sa, sb);
    let pts: Vec<i64> = (0..24).filter(|n| *n != 5).map(|n| n * 1001).collect();
    let got = native_yuv(&out);
    assert_eq!(got.len(), 25 * count);
    let rows = r["record_frames"].as_array().unwrap();
    assert_eq!(rows.len(), 25);
    let mut unique = std::collections::BTreeSet::new();
    for (i, rf) in (f0..f1).enumerate() {
        let (clip, source, base, start) = if rf < 140 {
            (&a, &sa, 2002, 120)
        } else {
            (&b, &sb, 5205, 140)
        };
        let tick_num = base * 5 + (rf - start) * 4004;
        let ordinal = pts.partition_point(|p| p * 5 <= tick_num) - 1;
        let expected = &source[ordinal * count..(ordinal + 1) * count];
        assert_eq!(&got[i * count..(i + 1) * count], expected, "record {rf}");
        let row = &rows[i];
        assert_eq!(row["clip_id"], *clip);
        assert_eq!(row["record_frame"], rf);
        assert_eq!(row["output_frame"], i);
        assert_eq!(row["source_ordinal"], ordinal);
        assert_eq!(row["source_query_tick_floor"], tick_num / 5);
        assert_eq!(
            row["original_picture_yuv420p_sha256"],
            kimo_core::deps::sha256_hex(expected)
        );
        unique.insert((clip, ordinal));
        if rf == 141 {
            assert_eq!(row["source_query_tick_num"], "30029");
            assert_eq!(row["source_query_tick_den"], "5");
            assert_eq!(ordinal, 4);
        }
    }
    assert_eq!(
        r["native_selected_unique_picture_bytes"],
        unique.len() * count
    );
    assert_eq!(r["native_output_picture_bytes"], got.len());
    assert_eq!(
        r["output_sha256"],
        kimo_core::deps::sha256_hex(&fs::read(&out).unwrap())
    );
    assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
    let probe=Command::new("ffprobe").args(["-v","error","-show_entries","stream=codec_type,codec_name,r_frame_rate,avg_frame_rate,time_base,duration_ts,sample_aspect_ratio,color_range,color_space,color_primaries,color_transfer,chroma_location:frame=best_effort_timestamp,key_frame,pict_type","-of","json"]).arg(&out).output().unwrap();
    assert!(probe.status.success());
    let p: Value = serde_json::from_slice(&probe.stdout).unwrap();
    let streams = p["streams"].as_array().unwrap();
    assert_eq!(streams.len(), 1);
    let st = &streams[0];
    assert_eq!(st["codec_name"], "h264");
    assert_eq!(st["r_frame_rate"], "30000/1001");
    assert_eq!(st["avg_frame_rate"], "30000/1001");
    assert_eq!(st["time_base"], "1/30000");
    assert_eq!(st["duration_ts"], 25025);
    assert_eq!(st["sample_aspect_ratio"], "1:1");
    for (k, w) in [
        ("color_range", "tv"),
        ("color_space", "bt709"),
        ("color_primaries", "bt709"),
        ("color_transfer", "bt709"),
        ("chroma_location", "left"),
    ] {
        assert_eq!(st[k], w);
    }
    for (i, frame) in p["frames"].as_array().unwrap().iter().enumerate() {
        assert_eq!(frame["best_effort_timestamp"], i * 1001);
        assert_eq!(frame["key_frame"], 1);
        assert_eq!(frame["pict_type"], "I");
    }
    // Ordinary explicit-original path remains independent of the separate draft.
    op(&mut s, "proxy_set_enabled", json!({"enabled":true}));
    let ordinary = op(
        &mut s,
        "render_frame",
        json!({"time":clip_record_seconds(141),"path":t.p("ordinary.png"),"inline":"never"}),
    );
    assert_eq!(ordinary["proxy_assets"], json!([]));
}
#[test]
fn verified_vfr_track_draft_refuses_stale_or_ambiguous_track_and_color_without_publication() {
    let t = Temp::new();
    let (mut s, tr, _a, b, _id, first, second, proxy_a, proxy_b) = vfr_track_setup(&t);
    let clean = s.project.clone();
    let refuse = t.p("never.mp4");
    let deny = |s: &mut Session, why: &str| {
        let before = serde_json::to_value(&s.project).unwrap();
        let e=dispatch(s,"proxy_preview_verified_vfr_track",&json!({"track_id":tr,"record_in_frame":123,"record_out_exclusive_frame":148,"path":refuse})).unwrap_err();
        assert!(e.contains(why), "expected {why}: {e}");
        assert!(!refuse.exists());
        assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
        assert!(
            !fs::read_dir(&t.0).unwrap().flatten().any(|e| e
                .file_name()
                .to_string_lossy()
                .starts_with(".kimo-vfr-track-draft-")),
            "leftover staged output"
        );
    };
    s.project.find_clip_mut(&b).unwrap().start = clip_record_seconds(141);
    deny(&mut s, "uncovered");
    s.project = clean.clone();
    s.project.find_clip_mut(&b).unwrap().start = clip_record_seconds(139);
    deny(&mut s, "overlapping");
    s.project = clean.clone();
    s.project
        .find_clip_mut(&b)
        .unwrap()
        .props
        .get_mut("x")
        .unwrap()
        .base = 1.;
    deny(&mut s, "plain forward");
    s.project = clean.clone();
    for path in [&first, &second, &proxy_a, &proxy_b] {
        let (bytes, mt) = changed(path);
        deny(&mut s, "content identity mismatch");
        restore(path, &bytes, mt);
    }
    let id_b = match &s.project.find_clip(&b).unwrap().source {
        kimo_core::model::Source::Media { asset } => asset.clone(),
        _ => panic!("media"),
    };
    s.project
        .proxies
        .entries
        .get_mut(&id_b)
        .unwrap()
        .verified_vfr
        .as_mut()
        .unwrap()
        .presentation_ticks[5] += 1;
    deny(&mut s, "packet clock differs");
    s.project = clean.clone();
    for (color, raster, why) in [
        (true, false, "identical explicit SDR"),
        (false, true, "common native picture raster"),
    ] {
        let src = t.p(if color {
            "different-color.mp4"
        } else {
            "different-raster.mp4"
        });
        movie_variant(&src, true, true, true, color, raster);
        let aid = op(&mut s, "import_media", json!({"path":src}))["asset_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let proxy = t.p(if color {
            "color-proxy.mp4"
        } else {
            "raster-proxy.mp4"
        });
        op(
            &mut s,
            "proxy_generate_verified_vfr",
            json!({"asset_id":aid,"path":proxy}),
        );
        s.project.find_clip_mut(&b).unwrap().source =
            kimo_core::model::Source::Media { asset: aid };
        deny(&mut s, why);
        s.project = clean.clone();
    }
    fs::write(&refuse, b"retain me").unwrap();
    let e=dispatch(&mut s,"proxy_preview_verified_vfr_track",&json!({"track_id":tr,"record_in_frame":123,"record_out_exclusive_frame":148,"path":refuse})).unwrap_err();
    assert!(e.contains("no overwrite"), "{e}");
    assert_eq!(fs::read(&refuse).unwrap(), b"retain me");
}
