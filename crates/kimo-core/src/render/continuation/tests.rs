use super::*;
use crate::commands::{dispatch, Session};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    sync::atomic::{AtomicU64, Ordering},
};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-continuation-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }
    fn path(&self, n: &str) -> PathBuf {
        self.0.join(n)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn fixture(path: &Path, vfr: bool) {
    let filter = if vfr {
        "select=not(eq(mod(n\\,9)\\,4)),setsar=1"
    } else {
        "setsar=1"
    };
    let o = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=96x64:r=30000/1001:d=10",
            "-vf",
            filter,
            "-filter_threads",
            "1",
            "-an",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "18",
            "-g",
            "60",
            "-bf",
            "2",
            "-sc_threshold",
            "0",
            "-threads:v",
            "1",
            "-x264-params",
            "colorprim=bt709:transfer=bt709:colormatrix=bt709:open-gop=0",
            "-color_range",
            "tv",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-chroma_sample_location",
            "left",
            "-video_track_timescale",
            "30000",
            "-enc_time_base",
            "1001:30000",
            "-fps_mode",
            "passthrough",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}
fn call(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn project(path: &Path, fps: f64, in_point: f64, duration: f64) -> (Project, String) {
    let mut s = Session::new();
    call(
        &mut s,
        "new_project",
        json!({"width":128,"height":80,"fps":fps,"render_quality":"legacy"}),
    );
    let asset = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let id=call(&mut s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":asset,"start":0.,"duration":duration,"in_point":in_point}))["clip_id"].as_str().unwrap().to_owned();
    (s.project, id)
}
fn enable(c: &mut Cache) {
    c.continuation.get_mut().unwrap().enabled = true;
}
fn member(c: &mut Cache) -> Option<PathBuf> {
    c.continuation
        .get_mut()
        .unwrap()
        .current
        .as_ref()
        .map(|x| x.snapshot.member().to_owned())
}
fn next(c: &mut Cache) -> Option<usize> {
    c.continuation
        .get_mut()
        .unwrap()
        .current
        .as_ref()
        .map(|x| x.next)
}
fn assert_range(p: &Project, id: &str, fast: &mut Cache, slow: &mut Cache, a: usize, b: usize) {
    prepare_range(p, fast, a as f64 / p.fps, b as f64 / p.fps).unwrap();
    prepare_range(p, slow, a as f64 / p.fps, b as f64 / p.fps).unwrap();
    let f = fast.frames_of(id).unwrap();
    let s = slow.frames_of(id).unwrap();
    assert!(
        f.covers(a, b) && s.covers(a, b),
        "requested complete record-grid windows"
    );
    for i in a..=b {
        assert_eq!(f.get(i), s.get(i), "record-grid frame {i}");
        let time = i as f64 / p.fps;
        assert_eq!(
            export_frame_rgba8(p, time, fast).unwrap(),
            export_frame_rgba8(p, time, slow).unwrap(),
            "complete native rendered RGBA at {i}"
        );
    }
}
#[test]
fn original_continuation_reuses_one_native_canonical_stream_across_overlaps_and_vfr_mixed_clock() {
    let t = Temp::new();
    for (vfr, fps, offset) in [
        (false, 30000. / 1001., 3. * 1001. / 30000.),
        (true, 25., 0.137),
    ] {
        let src = t.path(if vfr {
            "mixed-vfr.mp4"
        } else {
            "native-cfr.mp4"
        });
        fixture(&src, vfr);
        let (p, id) = project(&src, fps, offset, 8.0);
        if crate::hw::nvdec_for(src.to_str().unwrap()) {
            continue;
        }
        let mut fast = Cache::new();
        let mut slow = Cache::new();
        enable(&mut fast);
        assert_range(&p, &id, &mut fast, &mut slow, 0, 5);
        let snapshot = member(&mut fast).expect("eligible original continuation must start");
        assert_eq!(next(&mut fast), Some(24));
        for (a, b) in [(20, 31), (40, 52), (69, 75)] {
            assert_range(&p, &id, &mut fast, &mut slow, a, b);
            assert_eq!(
                member(&mut fast).as_ref(),
                Some(&snapshot),
                "cursor must retain one exact original checkout across sequential windows"
            );
        }
        let clone = fast.snapshot();
        assert!(!clone.continuation.lock().unwrap().enabled);
        assert!(
            clone.continuation.lock().unwrap().id().is_none(),
            "prefetch cache must not inherit exclusive live decoder"
        );
        // A real backwards seek outside the retained exact window closes
        // the decoder and replays the canonical in-point window instead.
        assert_range(&p, &id, &mut fast, &mut slow, 10, 15);
        assert!(member(&mut fast).is_none());
        assert!(!snapshot.parent().unwrap().exists());
        assert_range(&p, &id, &mut fast, &mut slow, 100, 108);
        let second = member(&mut fast).expect("new generation continuation");
        assert_ne!(second, snapshot);
        fast.begin_media_preview_scope();
        assert!(member(&mut fast).is_none());
        assert!(!second.parent().unwrap().exists());
        assert!(fast.frames_of(&id).is_none());
    }
}
#[test]
fn same_stat_original_change_drops_warm_continuation_and_replays_canonical() {
    let t = Temp::new();
    let src = t.path("padding.mp4");
    fixture(&src, false);
    fs::OpenOptions::new()
        .append(true)
        .open(&src)
        .unwrap()
        .write_all(b"\0\0\0\x0cfree1234")
        .unwrap();
    let (p, id) = project(&src, 30000. / 1001., 0., 8.0);
    if crate::hw::nvdec_for(src.to_str().unwrap()) {
        return;
    }
    let mut fast = Cache::new();
    let mut slow = Cache::new();
    enable(&mut fast);
    assert_range(&p, &id, &mut fast, &mut slow, 0, 4);
    let private = member(&mut fast).expect("live continuation");
    let mt = fs::metadata(&src).unwrap().modified().unwrap();
    let mut b = fs::read(&src).unwrap();
    let last = b.len() - 1;
    b[last] ^= 1;
    fs::write(&src, &b).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&src)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(mt))
        .unwrap();
    // Request wholly inside the warm frame buffer. Stat-only reuse would
    // miss the change. Snapshot proof must invalidate that entire buffer.
    assert_range(&p, &id, &mut fast, &mut Cache::new(), 5, 9);
    assert!(member(&mut fast).is_none());
    assert!(!private.parent().unwrap().exists());
}
#[test]
fn sequential_delivery_evidence_checks_original_again_even_after_cursor_release() {
    let t = Temp::new();
    let src = t.path("delivery.mp4");
    fixture(&src, false);
    fs::OpenOptions::new()
        .append(true)
        .open(&src)
        .unwrap()
        .write_all(b"\0\0\0\x0cfree1234")
        .unwrap();
    let (p, id) = project(&src, 30000. / 1001., 0., 3.0);
    if crate::hw::nvdec_for(src.to_str().unwrap()) {
        return;
    }
    let mut fast = Cache::new_export();
    let mut slow = Cache::new_export();
    enable(&mut fast);
    // Small explicit window is enough to exercise the same private
    // sequential export producer; normal export prefetch never enables it.
    prepare_window(&p, &mut fast, 0., 0., 7, false, false).unwrap();
    prepare_window(&p, &mut slow, 0., 0., 7, false, false).unwrap();
    assert_eq!(
        fast.frames_of(&id).unwrap().buf,
        slow.frames_of(&id).unwrap().buf
    );
    assert_eq!(fast.continuation.get_mut().unwrap().delivery.len(), 1);
    let private = member(&mut fast).unwrap();
    // An actual noncontiguous delivery request cannot use the retained
    // continuation, but may canonically replay the very same private bytes.
    // In particular it may not loose-bound decode the mutable original.
    let t60 = 60. / p.fps;
    prepare_window(&p, &mut fast, t60, t60, 7, false, false).unwrap();
    prepare_window(&p, &mut slow, t60, t60, 7, false, false).unwrap();
    assert_eq!(
        fast.frames_of(&id).unwrap().first,
        slow.frames_of(&id).unwrap().first
    );
    assert_eq!(
        fast.frames_of(&id).unwrap().buf,
        slow.frames_of(&id).unwrap().buf
    );
    assert!(member(&mut fast).is_none());
    assert!(!private.parent().unwrap().exists());
    assert_eq!(fast.continuation.get_mut().unwrap().delivery.len(), 1);
    let mt = fs::metadata(&src).unwrap().modified().unwrap();
    let mut b = fs::read(&src).unwrap();
    let last = b.len() - 1;
    b[last] ^= 1;
    fs::write(&src, &b).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&src)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(mt))
        .unwrap();
    // A second source version with unchanged size/mtime is never accepted
    // as the next part of an already bound delivery.
    let t75 = 75. / p.fps;
    let error = prepare_window(&p, &mut fast, t75, t75, 7, false, false).unwrap_err();
    assert!(
        error.contains("original changed") || error.contains("original source changed"),
        "{error}"
    );
    assert!(fast
        .finish_original_continuation_delivery()
        .unwrap_err()
        .contains("original source changed"));
}

#[test]
fn incomplete_native_continuation_is_discarded_before_legacy_source_tail_fallback() {
    let t = Temp::new();
    let src = t.path("short-source.mp4");
    fixture(&src, false);
    let (p, id) = project(&src, 25., 0., 18.0);
    if crate::hw::nvdec_for(src.to_str().unwrap()) {
        return;
    }
    let mut fast = Cache::new();
    let mut slow = Cache::new();
    enable(&mut fast);
    // A legacy authored clip can outlast its picture source. The ordinary
    // fallback policy is unchanged, but a partial continuation may never
    // be accepted as a complete exact window. Force a native EOF midway
    // through this requested ordinary lookahead.
    prepare_range(&p, &mut fast, 9.8, 9.8).unwrap();
    prepare_range(&p, &mut slow, 9.8, 9.8).unwrap();
    assert!(member(&mut fast).is_none());
    let a = fast.frames_of(&id).unwrap();
    let b = slow.frames_of(&id).unwrap();
    assert_eq!(a.first, b.first);
    assert_eq!(a.buf, b.buf);
    assert!(a.len() < 24 && a.len() > 0);
}

#[cfg(unix)]
#[test]
fn authored_parent_symlink_retarget_invalidates_warm_review_and_final_delivery() {
    use std::os::unix::fs::symlink;
    let t = Temp::new();
    let a = t.path("a");
    let b = t.path("b");
    let alias = t.path("review");
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    let original = a.join("clip.mp4");
    let replacement = b.join("clip.mp4");
    fixture(&original, false);
    fs::OpenOptions::new()
        .append(true)
        .open(&original)
        .unwrap()
        .write_all(b"\0\0\0\x0cfree1234")
        .unwrap();
    let mut changed = fs::read(&original).unwrap();
    let last = changed.len() - 1;
    changed[last] ^= 1;
    fs::write(&replacement, changed).unwrap();
    let mt = fs::metadata(&original).unwrap().modified().unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(mt))
        .unwrap();
    assert_eq!(
        fs::metadata(&original).unwrap().len(),
        fs::metadata(&replacement).unwrap().len()
    );
    symlink(&a, &alias).unwrap();
    let logical = alias.join("clip.mp4");
    let (mut p, id) = project(&original, 25., 0., 8.0);
    let Source::Media { asset } = &p.tracks[0].clips[0].source else {
        panic!("test original missing")
    };
    p.assets.get_mut(asset).unwrap().path = logical.to_str().unwrap().to_owned();
    if crate::hw::nvdec_for(logical.to_str().unwrap()) {
        return;
    }
    let mut review = Cache::new();
    let mut delivery = Cache::new_export();
    enable(&mut review);
    enable(&mut delivery);
    assert_range(&p, &id, &mut review, &mut Cache::new(), 0, 4);
    prepare_window(&p, &mut delivery, 0., 0., 7, false, false).unwrap();
    let private = member(&mut review).expect("live reviewed source");
    let delivered = member(&mut delivery).expect("live delivery source");
    assert_eq!(delivery.continuation.get_mut().unwrap().delivery.len(), 1);
    // Keep the original canonical target byte-identical and accessible,
    // changing only the actual authored parent route to same-stat B.
    fs::remove_file(&alias).unwrap();
    symlink(&b, &alias).unwrap();
    assert_range(&p, &id, &mut review, &mut Cache::new(), 5, 9);
    assert!(member(&mut review).is_none());
    assert!(!private.parent().unwrap().exists());
    assert!(delivery
        .finish_original_continuation_delivery()
        .unwrap_err()
        .contains("original source changed"));
    assert!(!delivered.parent().unwrap().exists());
}

#[test]
fn bound_delivery_reuses_immutable_warm_pixels_but_refuses_stale_final_publication() {
    let t = Temp::new();
    let source = t.path("warm-delivery.mp4");
    fixture(&source, false);
    fs::OpenOptions::new()
        .append(true)
        .open(&source)
        .unwrap()
        .write_all(b"\0\0\0\x0cfree1234")
        .unwrap();
    let (p, id) = project(&source, 25., 0., 8.0);
    if crate::hw::nvdec_for(source.to_str().unwrap()) {
        return;
    }
    let mut delivery = Cache::new_export();
    enable(&mut delivery);
    prepare_window(&p, &mut delivery, 0., 0., 7, false, false).unwrap();
    let snap = member(&mut delivery).unwrap();
    let original = delivery.frames_of(&id).unwrap().buf.clone();
    assert_eq!(next(&mut delivery), Some(7));
    let mt = fs::metadata(&source).unwrap().modified().unwrap();
    let mut b = fs::read(&source).unwrap();
    let last = b.len() - 1;
    b[last] ^= 1;
    fs::write(&source, b).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&source)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(mt))
        .unwrap();
    // No native reader is asked for another byte. The immutable raw cache
    // can safely render an already accepted frame despite a same-stat live
    // pathname mutation; a delivery may never publish that stale source.
    let at = 2. / p.fps;
    prepare_window(&p, &mut delivery, at, at, 7, false, false).unwrap();
    assert_eq!(next(&mut delivery), Some(7));
    assert_eq!(member(&mut delivery).unwrap(), snap);
    assert_eq!(delivery.frames_of(&id).unwrap().buf, original);
    assert!(delivery
        .finish_original_continuation_delivery()
        .unwrap_err()
        .contains("original source changed"));
    assert!(!snap.parent().unwrap().exists());
}
