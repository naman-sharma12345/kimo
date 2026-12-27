//! Exact original-media pin protection for direct picture consumers that do
//! not go through ordinary render source preparation. Real same-stat native
//! media/working-pixel/still decoys, plus content-pinned resource transfer.
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    model::Source,
    pixels,
};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // A coarse Windows clock can return the same instant for parallel
        // tests. Reserve a unique directory atomically and only delete the
        // directory this fixture actually created.
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-picture-pins-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("cannot reserve unique media test directory: {e}"),
            }
        }
    }
    fn p(&self, n: &str) -> PathBuf {
        self.0.join(n)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn reject(s: &mut Session, n: &str, a: Value, want: &str) {
    let before = serde_json::to_vec(&s.project).unwrap();
    let h = s.undo.len();
    let e = dispatch(s, n, &a).expect_err(n);
    assert!(e.contains(want), "{n}: {e}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!(s.undo.len(), h);
}
fn video(path: &Path, color: &str) {
    let q = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={color}:size=96x64:rate=25:duration=0.8"),
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libx264",
            "-g",
            "25",
            "-bf",
            "2",
            "-threads:v",
            "1",
            "-video_track_timescale",
            "25000",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(q.status.success(), "{}", String::from_utf8_lossy(&q.stderr));
}
fn pad(p: &Path, total: u64) {
    let n = total - std::fs::metadata(p).unwrap().len();
    assert!(n >= 8);
    let mut f = std::fs::OpenOptions::new().append(true).open(p).unwrap();
    f.write_all(&(n as u32).to_be_bytes()).unwrap();
    f.write_all(b"free").unwrap();
    f.write_all(&vec![0; n as usize - 8]).unwrap();
}
fn replace(path: &Path, decoy: &[u8]) -> Vec<u8> {
    let original = std::fs::read(path).unwrap();
    assert_eq!(original.len(), decoy.len());
    assert_ne!(original.as_slice(), decoy);
    let stamp = kimo_core::proxy::stamp(path).unwrap();
    let modified = std::fs::metadata(path).unwrap().modified().unwrap();
    std::fs::write(path, decoy).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert_eq!(kimo_core::proxy::stamp(path).unwrap(), stamp);
    original
}
fn sha(p: &Path) -> String {
    kimo_core::deps::sha256_hex(&std::fs::read(p).unwrap())
}
fn asset(s: &mut Session, p: &Path) -> String {
    op(s, "import_media", json!({"path":p}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned()
}
fn track(s: &mut Session) -> String {
    op(s, "add_track", json!({}))["track_id"]
        .as_str()
        .unwrap()
        .to_owned()
}
fn media(s: &mut Session, t: &str, a: &str) -> String {
    op(
        s,
        "add_clip",
        json!({"track_id":t,"source_type":"media","asset_id":a,"start":0.,"duration":0.8}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_owned()
}
fn small(s: &mut Session) {
    op(s, "new_project", json!({"width":96,"height":64,"fps":25}));
}
fn pin(s: &mut Session, a: &str) {
    op(s, "pin_original_media", json!({"asset_ids":[a]}));
}
fn png(color: [u8; 4]) -> Vec<u8> {
    // Real uncompressed zlib PNG; equal geometry and compression length for
    // the different valid pictures, not a fake file/header or trailing junk.
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], bytes: &[u8]) {
        out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(bytes);
        let mut c = 0xffffffffu32;
        for &b in kind.iter().chain(bytes) {
            c ^= b as u32;
            for _ in 0..8 {
                c = (c >> 1) ^ (0xedb88320u32 & 0u32.wrapping_sub(c & 1));
            }
        }
        out.extend_from_slice(&(!c).to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut h = Vec::new();
    h.extend_from_slice(&16u32.to_be_bytes());
    h.extend_from_slice(&16u32.to_be_bytes());
    h.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &h);
    let mut raw = Vec::new();
    for _ in 0..16 {
        raw.push(0);
        for _ in 0..16 {
            raw.extend_from_slice(&color);
        }
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::none());
    z.write_all(&raw).unwrap();
    chunk(&mut out, b"IDAT", &z.finish().unwrap());
    chunk(&mut out, b"IEND", &[]);
    out
}
#[test]
fn direct_trim_pixels_and_lottie_refuse_real_same_stat_pinned_picture_decoys() {
    let f = Fixture::new();
    let red = f.p("red.mov");
    let blue = f.p("blue.mov");
    video(&red, "red");
    video(&blue, "blue");
    let len = std::fs::metadata(&red)
        .unwrap()
        .len()
        .max(std::fs::metadata(&blue).unwrap().len())
        + 1024;
    pad(&red, len);
    pad(&blue, len);
    let mut s = Session::new();
    small(&mut s);
    let a = asset(&mut s, &red);
    let t = track(&mut s);
    let c = media(&mut s, &t, &a);
    pin(&mut s, &a);
    let before = f.p("monitor-before.png");
    let r = op(
        &mut s,
        "trim_monitor",
        json!({"clip_id":c,"path":before,"tile_px":64}),
    );
    assert_eq!(r["slots"][1]["status"], "ready");
    let original = replace(&red, &std::fs::read(&blue).unwrap());
    assert_eq!(op(&mut s, "verify_original_media", json!({}))["changed"], 1);
    let denied = f.p("unverified-monitor.png");
    reject(
        &mut s,
        "trim_monitor",
        json!({"clip_id":c,"path":denied,"tile_px":64}),
        "content identity mismatch",
    );
    assert!(!denied.exists());
    // Do not hash/refuse unrelated invalid pool entries when a different
    // source is the sole selected/adjacent picture.
    let other = asset(&mut s, &blue);
    let ot = track(&mut s);
    let oc = media(&mut s, &ot, &other);
    pin(&mut s, &other);
    assert_eq!(
        op(&mut s, "trim_monitor", json!({"clip_id":oc}))["slots"][1]["status"],
        "ready"
    );
    std::fs::write(&red, original).unwrap();
    let restored = f.p("monitor-restored.png");
    op(
        &mut s,
        "trim_monitor",
        json!({"clip_id":c,"path":restored,"tile_px":64}),
    );
    assert_eq!(sha(&restored), sha(&before));
    // Same geometry, finite valid working-linear native buffers. Direct
    // registered asset read cannot bypass the full original pin.
    small(&mut s);
    let source = f.p("native.kimopx");
    let a0 = Frame {
        w: 16,
        h: 16,
        d: vec![[1., 0., 0., 1.]; 256].into_iter().flatten().collect(),
    };
    let b0 = Frame {
        w: 16,
        h: 16,
        d: vec![[0., 0., 1., 1.]; 256].into_iter().flatten().collect(),
    };
    std::fs::write(&source, pixels::encode(&a0).unwrap()).unwrap();
    let native = asset(&mut s, &source);
    pin(&mut s, &native);
    let req = json!({"time":0,"source":{"asset_id":native},"points":[[0,0]]});
    assert_eq!(
        op(&mut s, "read_pixels", req.clone())["data"],
        json!([1., 0., 0., 1.])
    );
    let original = replace(&source, &pixels::encode(&b0).unwrap());
    assert_eq!(op(&mut s, "verify_original_media", json!({}))["changed"], 1);
    reject(
        &mut s,
        "read_pixels",
        req.clone(),
        "content identity mismatch",
    );
    std::fs::write(&source, original).unwrap();
    assert_eq!(
        op(&mut s, "read_pixels", req)["data"],
        json!([1., 0., 0., 1.])
    );
    // Embedded still exports must use the pinned byte identity, rather than
    // moving arbitrary same-name PNG bytes into the downstream deliverable.
    small(&mut s);
    let still = f.p("still.png");
    let red = png([255, 0, 0, 255]);
    let blue = png([0, 0, 255, 255]);
    std::fs::write(&still, &red).unwrap();
    let a = asset(&mut s, &still);
    let t = track(&mut s);
    media(&mut s, &t, &a);
    pin(&mut s, &a);
    let linked = op(&mut s, "export_lottie", json!({"embed_images":false}));
    assert!(linked["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w.as_str().is_some_and(
            |v| v.contains("external still reference does not carry a durable original-media pin")
        )));
    assert_eq!(linked["lottie"]["assets"][0]["e"], 0);
    let lottie = op(&mut s, "export_lottie", json!({"embed_images":true}));
    let embedded = lottie["lottie"]["assets"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|x| {
            x["p"]
                .as_str()
                .and_then(|s| s.split_once(";base64,").map(|(_, payload)| payload))
        })
        .unwrap();
    assert_eq!(pixels::b64_decode(embedded).unwrap(), red);
    let original = replace(&still, &blue);
    assert_eq!(op(&mut s, "verify_original_media", json!({}))["changed"], 1);
    let output = f.p("unverified-lottie.json");
    reject(
        &mut s,
        "export_lottie",
        json!({"embed_images":true,"path":output}),
        "content identity mismatch",
    );
    assert!(!output.exists());
    let output = f.p("unverified-linked-lottie.json");
    reject(
        &mut s,
        "export_lottie",
        json!({"embed_images":false,"path":output}),
        "content identity mismatch",
    );
    assert!(!output.exists());
    std::fs::write(&still, original).unwrap();
    assert_eq!(
        op(&mut s, "export_lottie", json!({"embed_images":true}))["lottie"],
        lottie["lottie"]
    );
}
#[test]
fn resource_pins_survive_lottie_outline_reads_and_unsupported_legacy_transfers_refuse() {
    let f = Fixture::new();
    let font = f.p("actual-ofl-title.ttf");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fonts/Montserrat-Var.ttf"),
        &font,
    )
    .unwrap();
    let mut library = Session::new();
    small(&mut library);
    let t = track(&mut library);
    let title = op(
        &mut library,
        "add_text",
        json!({"track_id":t,"text":"TITLE","font":font,"size":20.,"start":0.,"duration":0.8}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let g = op(&mut library, "group_clips", json!({"clip_ids":[title]}))["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let seq = op(
        &mut library,
        "publish_sequence_source",
        json!({"clip_id":g,"name":"Pinned graphic source"}),
    )["sequence_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let src = f.p("library.kimo");
    op(&mut library, "save_project", json!({"path":src}));
    let mut s = Session::new();
    small(&mut s);
    op(
        &mut s,
        "import_sequence_source",
        json!({"path":src,"sequence_id":seq}),
    );
    assert!(s.project.editorial.pinned_media.is_empty());
    let pinned_font = s
        .project
        .editorial
        .pinned_sequence_inputs
        .keys()
        .next()
        .unwrap()
        .clone();
    let t = track(&mut s);
    let id=op(&mut s,"add_text",json!({"track_id":t,"text":"TITLE","font":pinned_font,"size":20.,"start":0.,"duration":0.8}))["clip_id"].as_str().unwrap().to_owned();
    let before = op(&mut s, "export_lottie", json!({}));
    assert!(
        !before["lottie"]["layers"][0]["shapes"]
            .as_array()
            .unwrap()
            .is_empty(),
        "genuine pinned glyph outlines exported"
    );
    let mut decoy = std::fs::read(&font).unwrap();
    let i = decoy.len() - 1;
    decoy[i] ^= 1;
    let original = replace(&font, &decoy);
    let denied = f.p("unverified-outlines.json");
    reject(
        &mut s,
        "export_lottie",
        json!({"path":denied}),
        "content identity mismatch",
    );
    assert!(!denied.exists());
    std::fs::write(&font, original).unwrap();
    assert_eq!(
        op(&mut s, "export_lottie", json!({}))["lottie"],
        before["lottie"]
    );
    // A literal exact font reference does not survive media-free recipe
    // export. Ordinary authored templates can still be defined and used.
    op(
        &mut s,
        "template_define",
        json!({"name":"literal-title","ops":[{"tool":"add_text","args":{"track_id":t,"text":"TITLE","font":pinned_font,"start":0,"duration":1}}]}),
    );
    let denied = f.p("unverified-template.json");
    reject(
        &mut s,
        "template_list",
        json!({"export_path":denied}),
        "content-pinned font/LUT",
    );
    assert!(!denied.exists());
    let denied = f.p("unverified-template-package.json");
    reject(
        &mut s,
        "export_template_package",
        json!({"name":"literal-title","path":denied}),
        "content-pinned font/LUT",
    );
    assert!(!denied.exists());
    let pinned = f.p("pinned-text.kimo");
    op(&mut s, "save_project", json!({"path":pinned}));
    assert!(matches!(
        &s.project.find_clip(&id).unwrap().source,
        Source::Text { .. }
    ));
    let mut target = Session::new();
    small(&mut target);
    let dest = track(&mut target);
    let source = format!("file:{}", pinned.display());
    reject(
        &mut target,
        "import_clips",
        json!({"source":source,"clip_ids":[id],"track_id":dest}),
        "content-pinned font/LUT",
    );
    reject(
        &mut target,
        "project_merge",
        json!({"base":"current","theirs":source}),
        "differing content-pinned font/LUT",
    );
}

#[test]
fn pin_accepts_only_real_still_zero_or_single_frame_metadata_alias_without_retiming() {
    let f = Fixture::new();
    let still = f.p("timeless real image.png");
    std::fs::write(&still, png([19, 37, 59, 255])).unwrap();
    let mut s = Session::new();
    small(&mut s);
    let a = asset(&mut s, &still);
    // Exercise the opposite representation from the actual canonical-path
    // FFprobe response on *this* host. Windows can expose 0 vs 0.04 for the
    // same still on different path spellings; Linux generally reports zero.
    let canonical = still.canonicalize().unwrap();
    let (_, _, d, rate) = kimo_core::render::probe(canonical.to_str().unwrap()).unwrap();
    assert!(d == 0. || (d - 1. / rate).abs() <= 1e-6);
    let stored = if d == 0. { 1. / rate } else { 0. };
    s.project.assets.get_mut(&a).unwrap().duration = stored;
    pin(&mut s, &a);
    assert_eq!(s.project.assets[&a].duration, stored);
    assert_eq!(s.project.editorial.pinned_media[&a].duration, stored);
    assert_eq!(s.project.editorial.pinned_media[&a].sha256, sha(&still));
    assert_eq!(
        op(&mut s, "verify_original_media", json!({}))["verified"],
        1
    );

    // A real one-frame MOV has the same apparent duration/fps pair but is
    // timed media. The special still representation must never relax its
    // source clock, even if the filename is misleading.
    let mov = f.p("one timed frame.mov");
    let q = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "color=red:size=16x16:rate=25:duration=0.04",
            "-frames:v",
            "1",
            "-c:v",
            "libx264",
            "-threads:v",
            "1",
            "-pix_fmt",
            "yuv420p",
            "-video_track_timescale",
            "25000",
        ])
        .arg(&mov)
        .output()
        .unwrap();
    assert!(q.status.success(), "{}", String::from_utf8_lossy(&q.stderr));
    let (mw, mh, md, mr) = kimo_core::render::probe(mov.to_str().unwrap()).unwrap();
    assert_eq!((mw, mh, mr), (16, 16, 25.));
    assert!((md - 0.04).abs() < 1e-6);
    let m = asset(&mut s, &mov);
    s.project.assets.get_mut(&m).unwrap().duration = 0.;
    reject(
        &mut s,
        "pin_original_media",
        json!({"asset_ids":[m]}),
        "source-clock metadata disagrees",
    );
    // Emulate a validated-looking old project entry; original bytes are
    // still a MOV even if the user gave the asset a .png suffix. This may
    // fail during actual format probing or the timed-clock comparison.
    let masquerade = f.p("not a still.png");
    std::fs::copy(&mov, &masquerade).unwrap();
    let id = s.project.gen_id("asset");
    let mut asset = s.project.assets[&m].clone();
    asset.id = id.clone();
    asset.path = masquerade.to_string_lossy().into_owned();
    s.project.assets.insert(id.clone(), asset);
    let before = serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(&mut s, "pin_original_media", &json!({"asset_ids":[id]})).is_err());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
}
