//! RV-7 wiring: relative stored paths (media, LUT, font) resolve against the PROJECT FILE's directory, not the process CWD, in every reader
//! (render, export worker threads, text). Absolute paths behave exactly as before. Output paths stay caller-relative.
//! One #[test] on purpose: it changes the process CWD.
use kimo_core::commands::{dispatch, Session};
use serde_json::json;
use std::path::Path;
use std::process::Command;

fn sh(args: &[&str]) {
    let o = Command::new(args[0])
        .args(&args[1..])
        .output()
        .expect(args[0]);
    assert!(
        o.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}
const W: usize = 160;
const H: usize = 90;
const FRAMES: usize = 25;
// Keep the independent encoded-picture oracle, but never confuse a failed
// FFmpeg invocation (or partial stdout) with a rendered-pixel difference.
// One native decode/rawvideo encoder thread makes this diagnostic independent
// of host decoder thread-init/resource variation; Kimo export remains parallel.
#[derive(Debug, PartialEq, Eq)]
struct FrameDigest {
    dts: i64,
    pts: i64,
    duration: i64,
    bytes: usize,
    md5: String,
    sar: String,
}
fn framemd5(p: &str) -> Vec<FrameDigest> {
    let o = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-xerror",
            "-threads",
            "1",
            "-i",
            p,
            "-map",
            "0:v:0",
            "-an",
            "-c:v",
            "rawvideo",
            "-threads:v",
            "1",
            "-pix_fmt",
            "+yuv420p",
            "-fps_mode",
            "passthrough",
            "-f",
            "framemd5",
            "-",
        ])
        .output()
        .expect("FFmpeg frame digest");
    assert!(
        o.status.success() && o.stderr.is_empty(),
        "{p}: FFmpeg framemd5 failed ({:?}): {}",
        o.status.code(),
        String::from_utf8_lossy(&o.stderr)
    );
    let text = String::from_utf8(o.stdout).expect("UTF8 framemd5");
    assert!(
        text.lines()
            .any(|s| s.strip_prefix("#tb 0:").is_some_and(|v| v.trim() == "1/25")),
        "{p}: incorrect native decoded picture timebase: {text}"
    );
    for expected in [
        "#dimensions 0: 160x90",
        "#hash: MD5",
        "#codec_id 0: rawvideo",
    ] {
        assert!(
            text.lines().any(|line| line.trim() == expected),
            "{p}: missing native frame digest header {expected}: {text}"
        );
    }
    // Some verified FFmpeg builds report unspecified SAR as 0/1; compare
    // the actual header across all runs instead of assuming square metadata.
    let sar = text
        .lines()
        .find_map(|line| line.strip_prefix("#sar 0:"))
        .map(str::trim)
        .expect("native decoded picture SAR");
    assert!(
        matches!(sar, "0/1" | "1/1"),
        "{p}: unexpected sample aspect ratio {sar}"
    );
    let rows: Vec<_> = text
        .lines()
        .filter(|s| !s.starts_with('#') && !s.trim().is_empty())
        .map(|line| {
            let f: Vec<_> = line.split(',').map(str::trim).collect();
            assert!(
                f.len() == 6 && f[0] == "0",
                "{p}: malformed video frame digest {line}"
            );
            let d = FrameDigest {
                dts: f[1].parse().expect("frame dts"),
                pts: f[2].parse().expect("frame pts"),
                duration: f[3].parse().expect("frame duration"),
                bytes: f[4].parse().expect("frame bytes"),
                md5: f[5].to_owned(),
                sar: sar.to_owned(),
            };
            assert!(
                d.md5.len() == 32 && d.md5.bytes().all(|c| c.is_ascii_hexdigit()),
                "{p}: invalid MD5 {line}"
            );
            d
        })
        .collect();
    assert_eq!(
        rows.len(),
        FRAMES,
        "{p}: decoded picture count mismatch; complete rows {rows:?}"
    );
    for (i, r) in rows.iter().enumerate() {
        assert_eq!(
            (r.dts, r.pts, r.duration, r.bytes),
            (i as i64, i as i64, 1, W * H * 3 / 2),
            "{p}: picture clock or complete frame extent differs at {i}: {r:?}"
        );
    }
    rows
}
fn same_encoded(a: &[FrameDigest], b: &[FrameDigest], label: &str) {
    assert_eq!(a.len(), FRAMES);
    assert_eq!(b.len(), FRAMES);
    for (i, (a, b)) in a.iter().zip(b).enumerate() {
        assert_eq!(
            a, b,
            "{label}: native decoded encoded video frame {i} differs"
        );
    }
}
/// Independent whole-picture renderer oracle before H.264. The test scene is
/// legacy opaque RGBA8, so export_frame_rgba8 uses the same native picture
/// conversion as the actual export worker; no encoder can hide a path bug.
fn parallel_rgba(p: &kimo_core::model::Project) -> Vec<Vec<u8>> {
    let mut cache = kimo_core::render::Cache::new_export();
    kimo_core::render::prepare_export_range(p, &mut cache, 0., (FRAMES - 1) as f64 / p.fps)
        .expect("prepare complete native picture window");
    let mut rows = std::thread::scope(|sc| {
        let mut workers = Vec::new();
        for worker in 0..4 {
            let cache = &cache;
            workers.push(sc.spawn(move || {
                (worker..FRAMES)
                    .step_by(4)
                    .map(|i| {
                        let rgba =
                            kimo_core::render::export_frame_rgba8(p, i as f64 / p.fps, cache)
                                .unwrap_or_else(|e| panic!("parallel native RGBA frame {i}: {e}"));
                        assert_eq!(rgba.len(), W * H * 4, "complete RGBA frame {i}");
                        (i, rgba)
                    })
                    .collect::<Vec<_>>()
            }));
        }
        workers
            .into_iter()
            .flat_map(|w| w.join().expect("native renderer worker"))
            .collect::<Vec<_>>()
    });
    rows.sort_by_key(|(i, _)| *i);
    assert_eq!(rows.len(), FRAMES);
    rows.into_iter()
        .enumerate()
        .map(|(i, (j, b))| {
            assert_eq!(i, j);
            b
        })
        .collect()
}
fn same_raw(a: &[Vec<u8>], b: &[Vec<u8>], label: &str) {
    assert_eq!(a.len(), FRAMES);
    assert_eq!(b.len(), FRAMES);
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        assert_eq!(x.len(), W * H * 4);
        assert_eq!(y.len(), W * H * 4);
        if let Some(j) = x.iter().zip(y).position(|(a, b)| a != b) {
            panic!(
                "{label}: native raw parallel picture frame {i} differs at RGBA byte {j}: {} vs {}",
                x[j], y[j]
            );
        }
    }
}

fn bytes(p: &str) -> Vec<u8> {
    std::fs::read(p).unwrap_or_else(|e| panic!("{p}: {e}"))
}
fn find_font() -> Option<String> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fonts/Montserrat-Var.ttf");
    assert!(p.is_file(), "missing bundled font fixture: {}", p.display());
    Some(p.to_str().unwrap().to_string())
}

#[test]
fn relative_paths_resolve_against_project_dir() {
    let root = std::env::temp_dir().join(format!("kimo_wiring_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let a = root.join("A");
    let other = root.join("elsewhere");
    std::fs::create_dir_all(a.join("media")).unwrap();
    std::fs::create_dir_all(a.join("luts")).unwrap();
    std::fs::create_dir_all(a.join("fonts")).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    sh(&[
        "ffmpeg",
        "-v",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=160x90:rate=25:duration=1",
        "-pix_fmt",
        "yuv420p",
        a.join("media/v.mp4").to_str().unwrap(),
    ]);
    let cube = "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n"; // identity
    let cube_inv = "LUT_3D_SIZE 2\n1 1 1\n0 1 1\n1 0 1\n0 0 1\n1 1 0\n0 1 0\n1 0 0\n0 0 0\n"; // inverts: visible in the frames
    let _ = cube;
    std::fs::write(a.join("luts/look.cube"), cube_inv).unwrap();
    let font = find_font();
    if let Some(f) = &font {
        std::fs::copy(f, a.join("fonts/f.ttf")).unwrap();
    }
    let ab = |p: &str| a.join(p).to_str().unwrap().to_string();

    let mut ss = Session::new();
    let mut c = |ss: &mut Session, n: &str, v: serde_json::Value| {
        dispatch(ss, n, &v).unwrap_or_else(|e| panic!("{n}: {e}"))
    };
    c(
        &mut ss,
        "project_set",
        json!({"width": 160, "height": 90, "fps": 25}),
    );
    let tid = c(&mut ss, "add_track", json!({}))["track_id"]
        .as_str()
        .unwrap()
        .to_string();
    let asset = c(&mut ss, "import_media", json!({"path": ab("media/v.mp4")}))["asset_id"]
        .as_str()
        .unwrap()
        .to_string();
    let clip = c(&mut ss, "add_clip", json!({"track_id": tid, "source_type": "media", "asset_id": asset, "start": 0, "duration": 1}))["clip_id"].as_str().unwrap().to_string();
    c(
        &mut ss,
        "add_effect",
        json!({"clip_id": clip, "kind": "lut", "strings": {"path": ab("luts/look.cube")}}),
    );
    if font.is_some() {
        let t = c(&mut ss, "add_track", json!({}))["track_id"]
            .as_str()
            .unwrap()
            .to_string();
        c(
            &mut ss,
            "add_text",
            json!({"track_id": t, "text": "Hello", "start": 0, "duration": 1, "size": 30, "font": ab("fonts/f.ttf")}),
        );
    }

    // reference: absolute paths
    let (ref_png, ref_mp4) = (
        root.join("ref.png").to_str().unwrap().to_string(),
        root.join("ref.mp4").to_str().unwrap().to_string(),
    );
    c(
        &mut ss,
        "render_frame",
        json!({"time": 0.5, "path": ref_png}),
    );
    let ref_raw = parallel_rgba(&ss.project);
    c(
        &mut ss,
        "export",
        json!({"path": ref_mp4,"crf":18,"low_memory":false,"audio":true}),
    );
    let ref_encoded = framemd5(&ref_mp4);

    // rewrite every reference to a path relative to A and save the project in A
    for r in ss.project.external_refs() {
        if r.family {
            continue;
        }
        let rel = Path::new(&r.path)
            .strip_prefix(&a)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        ss.project.set_ref(&r.field, &rel).unwrap();
    }
    assert!(
        ss.project
            .external_refs()
            .iter()
            .all(|r| r.family || !Path::new(&r.path).is_absolute()),
        "paths were not made relative"
    );
    let proj = ab("p.kimo");
    c(&mut ss, "save_project", json!({"path": proj}));

    // failing row on the old behaviour: a project without a base dir reads relative paths from the CWD (here: elsewhere) and cannot render
    // Same relative font path exists in the process CWD, but is deliberately
    // not a valid font. The project directory has precedence.
    if font.is_some() {
        std::fs::create_dir_all(other.join("fonts")).unwrap();
        std::fs::write(other.join("fonts/f.ttf"), b"wrong cwd font").unwrap();
    }
    let original_cwd = std::env::current_dir().unwrap();
    std::env::set_current_dir(&other).unwrap();
    {
        let mut raw = Session::new();
        raw.project = serde_json::from_str(&std::fs::read_to_string(&proj).unwrap()).unwrap();
        kimo_core::deps::set_base_dir(None);
        assert!(
            dispatch(
                &mut raw,
                "render_frame",
                &json!({"time": 0.5, "path": "no_base.png"})
            )
            .is_err(),
            "relative media must not resolve without a base dir"
        );
    }

    // fresh session, CWD elsewhere, absolute project path: must match the absolute-path reference bit for bit
    let mut b = Session::new();
    c(&mut b, "load_project", json!({"path": proj}));
    if font.is_some() {
        let resolved = kimo_core::text::resolve_font("fonts/f.ttf");
        assert_eq!(
            std::fs::canonicalize(resolved).unwrap(),
            std::fs::canonicalize(a.join("fonts/f.ttf")).unwrap()
        );
    }
    let (b_png, b_mp4) = (
        root.join("b.png").to_str().unwrap().to_string(),
        root.join("b.mp4").to_str().unwrap().to_string(),
    );
    c(&mut b, "render_frame", json!({"time": 0.5, "path": b_png}));
    assert_eq!(
        bytes(&ref_png),
        bytes(&b_png),
        "frame differs when paths are relative"
    );
    same_raw(
        &ref_raw,
        &parallel_rgba(&b.project),
        "absolute versus ordinary relative paths",
    );
    c(
        &mut b,
        "export",
        json!({"path": b_mp4,"crf":18,"low_memory":false,"audio":true}),
    );
    same_encoded(
        &ref_encoded,
        &framemd5(&b_mp4),
        "absolute versus ordinary relative paths",
    );

    // An unrelated loaded session can change BASE_DIR while b is still
    // rendering. Give that conflicting directory equally-named media/LUT
    // and a deliberately invalid font: neither a worker nor a static layer
    // cache may use the process-global base rather than b's owning base.
    std::fs::create_dir_all(other.join("luts")).unwrap();
    std::fs::create_dir_all(other.join("media")).unwrap();
    std::fs::write(other.join("luts/look.cube"), cube).unwrap();
    sh(&[
        "ffmpeg",
        "-v",
        "error",
        "-f",
        "lavfi",
        "-i",
        "color=c=magenta:size=160x90:rate=25:duration=1",
        "-pix_fmt",
        "yuv420p",
        other.join("media/v.mp4").to_str().unwrap(),
    ]);
    let mut poisoned = Session::new();
    c(&mut poisoned, "load_project", json!({"path":proj}));
    kimo_core::deps::set_base_dir(Some(other.clone()));
    // Standalone readers still honor the ambient base. A fresh render/cache
    // must instead follow its owning Project, even before any frame can warm.
    assert_eq!(
        std::fs::canonicalize(kimo_core::text::resolve_font("fonts/f.ttf")).unwrap(),
        std::fs::canonicalize(other.join("fonts/f.ttf")).unwrap()
    );
    assert_eq!(
        std::fs::canonicalize(kimo_core::deps::resolve_str("luts/look.cube")).unwrap(),
        std::fs::canonicalize(other.join("luts/look.cube")).unwrap()
    );
    let poisoned_png = root.join("poisoned.png").to_str().unwrap().to_owned();
    c(
        &mut poisoned,
        "render_frame",
        json!({"time":0.5,"path":poisoned_png}),
    );
    assert_eq!(
        bytes(&ref_png),
        bytes(&poisoned_png),
        "fresh still with another session's global base"
    );
    same_raw(
        &ref_raw,
        &parallel_rgba(&poisoned.project),
        "relative project with poisoned process-global base",
    );
    let poisoned_mp4 = root.join("poisoned.mp4").to_str().unwrap().to_string();
    c(
        &mut poisoned,
        "export",
        json!({"path":poisoned_mp4,"crf":18,"low_memory":false,"audio":true}),
    );
    same_encoded(
        &ref_encoded,
        &framemd5(&poisoned_mp4),
        "relative export with poisoned process-global base",
    );
    assert_eq!(
        kimo_core::deps::base_dir().as_deref(),
        Some(&other),
        "render scope must not mutate another session's process-global base"
    );
    // output paths are NOT rebased: a relative output lands in the CWD
    c(
        &mut poisoned,
        "render_frame",
        json!({"time": 0.5, "path": "out_rel.png"}),
    );
    assert!(other.join("out_rel.png").exists() && !a.join("out_rel.png").exists());
    // the LUT really took effect (inverted vs the source): frame is not the plain media frame
    sh(&[
        "ffmpeg",
        "-v",
        "error",
        "-ss",
        "0.5",
        "-i",
        a.join("media/v.mp4").to_str().unwrap(),
        "-frames:v",
        "1",
        root.join("plain.png").to_str().unwrap(),
    ]);
    assert_ne!(
        bytes(&b_png),
        bytes(root.join("plain.png").to_str().unwrap())
    );
    // Exercise a generic deep deps::resolve_str reader, not only font/LUT.
    // Pixel-expression aux1 reads a genuine independently stored native
    // KIMOPX raster; decoy with identical geometry produces different color.
    for (dir, rgba) in [
        (&a, [0.25f32, 0.5, 0.75, 1.]),
        (&other, [0.75f32, 0.25, 0.125, 1.]),
    ] {
        std::fs::create_dir_all(dir.join("aux")).unwrap();
        let mut f = kimo_core::effects::Frame::new(W, H);
        for pixel in f.d.chunks_exact_mut(4) {
            pixel.copy_from_slice(&rgba);
        }
        std::fs::write(
            dir.join("aux/plate.kimopx"),
            kimo_core::pixels::encode(&f).unwrap(),
        )
        .unwrap();
    }
    let mut aux = Session::new();
    c(
        &mut aux,
        "project_set",
        json!({"width":W,"height":H,"fps":25}),
    );
    let tr = c(&mut aux, "add_track", json!({}))["track_id"].clone();
    let id = c(
        &mut aux,
        "add_clip",
        json!({"track_id":tr,"source_type":"solid","color":[0.1,0.2,0.3],"start":0,"duration":1}),
    )["clip_id"]
        .clone();
    c(
        &mut aux,
        "add_effect",
        json!({"clip_id":id,"kind":"pixel_expr","strings":{"expr":"aux1(0,0)","aux_path":ab("aux/plate.kimopx")}}),
    );
    let aux_expected = parallel_rgba(&aux.project);
    assert_eq!(&aux_expected[0][..4], &[64, 128, 191, 255]);
    for r in aux.project.external_refs() {
        if !r.family {
            let rel = Path::new(&r.path)
                .strip_prefix(&a)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            aux.project.set_ref(&r.field, &rel).unwrap();
        }
    }
    let aux_proj = ab("aux.kimo");
    c(&mut aux, "save_project", json!({"path":aux_proj}));
    let mut aux_loaded = Session::new();
    c(&mut aux_loaded, "load_project", json!({"path":aux_proj}));
    kimo_core::deps::set_base_dir(Some(other.clone()));
    assert_eq!(
        std::fs::canonicalize(kimo_core::deps::resolve_str("aux/plate.kimopx")).unwrap(),
        std::fs::canonicalize(other.join("aux/plate.kimopx")).unwrap()
    );
    same_raw(
        &aux_expected,
        &parallel_rgba(&aux_loaded.project),
        "relative auxiliary reader with poisoned global base",
    );
    // An unsaved project explicitly has no project base: its worker readers
    // should resolve against actual CWD, not the loaded session's base.
    let mut unsaved = aux_loaded.project.clone();
    unsaved.base_dir = None;
    kimo_core::deps::set_base_dir(Some(a.clone()));
    assert_eq!(
        std::fs::canonicalize(kimo_core::deps::resolve_str("aux/plate.kimopx")).unwrap(),
        std::fs::canonicalize(a.join("aux/plate.kimopx")).unwrap()
    );
    let raw_unsaved = parallel_rgba(&unsaved);
    assert_eq!(&raw_unsaved[0][..4], &[191, 64, 32, 255]);
    assert_ne!(
        raw_unsaved, aux_expected,
        "scoped None must resolve against CWD, not ambient loaded-project base"
    );
    kimo_core::deps::set_base_dir(None);
    std::env::set_current_dir(original_cwd).unwrap();
    let _ = std::fs::remove_dir_all(&root);
}
