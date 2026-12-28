use super::*;
use crate::commands::{dispatch, Session};
use serde_json::json;
use std::{
    fs,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-bound-job-test-{}-{}",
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
fn fixture(path: &Path, flip: bool) {
    let filter = if flip { "hflip,setsar=1" } else { "setsar=1" };
    let o = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=96x64:r=25:d=1",
            "-vf",
            filter,
            "-filter_threads",
            "1",
            "-an",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-threads:v",
            "1",
            "-preset",
            "ultrafast",
            "-crf",
            "18",
            "-g",
            "25",
            "-bf",
            "2",
            "-sc_threshold",
            "0",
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
            "1000",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}
fn raw(path: &Path) -> Vec<u8> {
    let o = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-an",
            "-pix_fmt",
            "yuv420p",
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
    assert!(o.status.success());
    o.stdout
}
fn equal_files(t: &Temp) -> (PathBuf, Vec<u8>, Vec<u8>) {
    let a = t.path("original.mp4");
    let b = t.path("decoy.mp4");
    fixture(&a, false);
    fixture(&b, true);
    assert_ne!(raw(&a), raw(&b));
    let mut x = fs::read(&a).unwrap();
    let mut y = fs::read(&b).unwrap();
    let total = x.len().max(y.len()) + 8;
    for v in [&mut x, &mut y] {
        let n = total - v.len();
        v.extend_from_slice(&(n as u32).to_be_bytes());
        v.extend_from_slice(b"free");
        v.resize(total, 0);
    }
    fs::write(&a, &x).unwrap();
    fs::write(&b, &y).unwrap();
    (a, x, y)
}
fn replace_same_stat(a: &Path, b: &[u8]) {
    let md = fs::metadata(a).unwrap();
    assert_eq!(md.len(), b.len() as u64);
    let time = md.modified().unwrap();
    fs::write(a, b).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(a)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(time))
        .unwrap();
    assert_eq!(fs::metadata(a).unwrap().modified().unwrap(), time);
}
fn project(path: &Path) -> Project {
    let mut ss = Session::new();
    let call = |s: &mut Session, n: &str, v: &Value| dispatch(s, n, v).unwrap();
    call(
        &mut ss,
        "new_project",
        &json!({"width":96,"height":64,"fps":25,"render_quality":"legacy"}),
    );
    let a = call(&mut ss, "import_media", &json!({"path":path}))["asset_id"].clone();
    let t = call(&mut ss, "add_track", &json!({}))["track_id"].clone();
    call(
        &mut ss,
        "add_clip",
        &json!({"track_id":t,"source_type":"media","asset_id":a,"start":0,"duration":1}),
    );
    ss.project
}
#[test]
fn canonical_dependency_key_and_consumed_source_snapshot_change_for_valid_same_stat_media() {
    let t = Temp::new();
    let (src, a, b) = equal_files(&t);
    let p = project(&src);
    let stale = crate::deps::hash_file(&src, true).unwrap().0;
    let old = JobSources::prepare(&p).unwrap();
    let original_member = Path::new(&old.project.assets.values().next().unwrap().path);
    assert_eq!(fs::read(original_member).unwrap(), a);
    let ma =
        crate::ext::export_manifest::build_bound(&old.project, 0, 25, 25, false, old.files.clone())
            .unwrap();
    replace_same_stat(&src, &b);
    assert_eq!(
        crate::deps::hash_file(&src, true).unwrap().0,
        stale,
        "warm legacy stat-keyed digest stayed stale in this adversary"
    );
    assert!(old.verify_current().is_err());
    let new = JobSources::prepare(&p).unwrap();
    let new_member = Path::new(&new.project.assets.values().next().unwrap().path);
    assert_eq!(fs::read(new_member).unwrap(), b);
    assert_eq!(raw(&src), raw(new_member));
    let mb =
        crate::ext::export_manifest::build_bound(&new.project, 0, 25, 25, false, new.files.clone())
            .unwrap();
    assert_ne!(ma["project_hash"], mb["project_hash"]);
    assert_ne!(ma["chunks"][0]["key"], mb["chunks"][0]["key"]);
    assert_eq!(fs::read(original_member).unwrap(), a);
    new.verify_current().unwrap();
    let mut unbound = new.project.clone();
    unbound.assets.values_mut().next().unwrap().path = src.to_str().unwrap().to_owned();
    assert!(crate::ext::export_manifest::build_bound(
        &unbound,
        0,
        25,
        25,
        false,
        new.files.clone()
    )
    .is_err());
}
#[test]
fn immutable_join_rejects_different_valid_same_stat_indexed_chunk() {
    let t = Temp::new();
    let (src, a, b) = equal_files(&t);
    let before = fresh_chunk(&src).unwrap();
    let stale = crate::deps::hash_file(&src, true).unwrap().0;
    let index = json!({"chunks":{"0":{"bytes":before.stamp.bytes,"sha256":before.sha256,"range":[0,25],"frames":25,"producer":PRODUCER}}});
    let paths = vec![src.to_str().unwrap().to_owned()];
    let receipts = JobParts::capture(&paths, &index, true).unwrap();
    let inputs = receipts.paths().unwrap();
    let checkout = Path::new(&inputs[0]);
    assert_ne!(checkout, src.as_path());
    assert_eq!(fs::read(checkout).unwrap(), a);
    replace_same_stat(&src, &b);
    assert_eq!(crate::deps::hash_file(&src, true).unwrap().0, stale);
    assert_ne!(fresh_chunk(&src).unwrap().sha256, stale);
    assert!(JobParts::capture(&paths, &index, true).is_err());
    assert!(receipts.verify_current().is_err());
    assert_eq!(fs::read(checkout).unwrap(), a);
    assert_ne!(raw(checkout), raw(&src));
    let private = checkout.parent().unwrap().to_owned();
    drop(receipts);
    assert!(!private.exists());
}

#[test]
fn dependency_free_procedural_shape_keys_are_bound_without_any_file_checkout() {
    let mut s = Session::new();
    let call = |s: &mut Session, n: &str, v: &Value| dispatch(s, n, v).unwrap();
    call(
        &mut s,
        "project_set",
        &json!({"width":96,"height":64,"fps":25}),
    );
    let track = call(&mut s, "add_track", &json!({}))["track_id"].clone();
    let id = call(
        &mut s,
        "add_shape",
        &json!({"track_id":track,"shape":"rect","width":20,"height":20,"start":0,"duration":2}),
    )["clip_id"]
        .clone();
    let a = JobSources::prepare(&s.project).unwrap();
    assert!(a.files.is_empty());
    let old =
        crate::ext::export_manifest::build_bound(&a.project, 0, 50, 25, false, a.files.clone())
            .unwrap();
    call(
        &mut s,
        "set_keyframes",
        &json!({"clip_id":id,"property":"opacity","keys":[{"t":0.,"v":1.},{"t":1.,"v":0.4}]}),
    );
    let b = JobSources::prepare(&s.project).unwrap();
    assert!(b.files.is_empty());
    let new =
        crate::ext::export_manifest::build_bound(&b.project, 0, 50, 25, false, b.files.clone())
            .unwrap();
    assert_ne!(old["project_hash"], new["project_hash"]);
}
