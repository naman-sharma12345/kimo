//! Genuine SDK-authored mixed HALF/FLOAT, NO/ZIPS fixtures, including true
//! volume samples. This test has no runtime Python/ASWF SDK dependency.
use exr::prelude::read_first_rgba_layer_from_file;
use kimo_core::commands::{dispatch, Session};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/deep")
        .join(name)
}
struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!(
            "kimo-deep-{}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn path(&self, s: &str) -> PathBuf {
        self.0.join(s)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn call(op: &str, args: Value) -> Result<Value, String> {
    dispatch(&mut Session::new(), op, &args)
}
fn flat(src: &Path, dst: &Path) -> Result<Value, String> {
    call("flatten_deep_exr", json!({"source_path":src,"path":dst}))
}
fn pixels(path: &Path) -> Vec<[f32; 4]> {
    read_first_rgba_layer_from_file(
        path,
        |size, _| vec![vec![[0f32; 4]; size.width()]; size.height()],
        |p, pos, (r, g, b, a): (f32, f32, f32, f32)| p[pos.y()][pos.x()] = [r, g, b, a],
    )
    .unwrap()
    .layer_data
    .channel_data
    .pixels
    .into_iter()
    .flatten()
    .collect()
}
fn approx(have: &[[f32; 4]], want: &[[f32; 4]]) {
    assert_eq!(have.len(), want.len());
    for (a, b) in have.iter().zip(want) {
        for (x, y) in a.iter().zip(b) {
            assert!((x - y).abs() < 2e-6, "{a:?} does not match {b:?}");
        }
    }
}
#[test]
fn sdk_authored_plates_tidy_flat_holdout_and_symmetry() {
    let d = Dir::new();
    let a = fixture("beauty.exr");
    let b = fixture("matte.exr");
    let merged = d.path("merged.exr");
    let out = d.path("flat.exr");
    let r = call(
        "merge_deep_exr",
        json!({"source_path":a,"other_path":b,"path":merged}),
    )
    .unwrap();
    assert_eq!(r["source_samples"], 5);
    assert_eq!(r["other_samples"], 4);
    assert_eq!(r["output_deep_samples"], 10);
    assert_eq!(r["data_window"], json!([-2, 3, 0, 4]));
    assert_eq!(r["display_window"], json!([-4, 0, 1, 5]));
    let r = flat(&merged, &out).unwrap();
    assert_eq!(r["source_samples"], 10);
    let actual = pixels(&out);
    approx(
        &actual,
        &[
            [2., -1., 4., 1.],
            [0.75, 0., 1.5, 0.75],
            [0.; 4],
            [-4., 6., 0., 0.],
            [11. / 6., 0., 4. / 3., 0.9375],
            [0.5, 2., 0., 1.],
        ],
    );
    let reversed = d.path("reversed.exr");
    call(
        "merge_deep_exr",
        json!({"source_path":b,"other_path":a,"path":reversed}),
    )
    .unwrap();
    assert_eq!(fs::read(&merged).unwrap(), fs::read(reversed).unwrap());
    let r = call(
        "holdout_deep_exr",
        json!({"source_path":a,"holdout_path":b,"path":out}),
    )
    .unwrap();
    assert_eq!(r["alpha"], "associated");
    approx(
        &pixels(&out),
        &[
            [2., -1., 0., 0.5],
            [0.75, 0., 0., 0.375],
            [0.; 4],
            [-4., 6., 0., 0.],
            [0.; 4],
            [0.5, 2., 0., 1.],
        ],
    );
}
#[test]
fn implicit_points_compressed_counts_empty_rows_and_tiny_alpha() {
    let d = Dir::new();
    let p = d.path("flat.exr");
    let r = flat(&fixture("points.exr"), &p).unwrap();
    assert_eq!(r["source_samples"], 64);
    let px = pixels(&p);
    assert_eq!(&px[..64], &[[-3., 4., 6., 1e-20]; 64]);
    assert_eq!(&px[64..], &[[0.; 4]; 64]);
}
// Locate an SDK-authored header value or offset table, independent of Kimo's reader.
fn attr(bytes: &[u8], name: &str) -> (usize, usize) {
    let mut i = 8;
    while bytes[i] != 0 {
        let len = bytes[i..].iter().position(|x| *x == 0).unwrap();
        let n = &bytes[i..i + len];
        i += len + 1;
        i += bytes[i..].iter().position(|x| *x == 0).unwrap() + 1;
        let len = u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
        i += 4;
        if n == name.as_bytes() {
            return (i, len);
        }
        i += len;
    }
    assert_eq!(name, "");
    (i + 1, 0)
}
#[test]
fn malformed_data_cannot_publish_or_clobber() {
    let d = Dir::new();
    let bad = d.path("damaged.exr");
    let out = d.path("master.exr");
    fs::write(&out, b"previous master").unwrap();
    let check = |bytes: &[u8]| {
        fs::write(&bad, bytes).unwrap();
        let e = flat(&bad, &out).unwrap_err();
        assert!(!e.is_empty());
        assert_eq!(fs::read(&out).unwrap(), b"previous master");
    };
    let original = fs::read(fixture("beauty.exr")).unwrap();
    let table = attr(&original, "").0;
    let first = u64::from_le_bytes(original[table..table + 8].try_into().unwrap()) as usize;
    for (idx, data) in [
        (4, 0x1802u32.to_le_bytes().to_vec()),
        (table, u64::MAX.to_le_bytes().to_vec()),
        (table + 8, (first as u64).to_le_bytes().to_vec()),
        (first, 42i32.to_le_bytes().to_vec()),
        (first + 4, u64::MAX.to_le_bytes().to_vec()),
        (first + 20, u64::MAX.to_le_bytes().to_vec()),
        (first + 28, 4097u32.to_le_bytes().to_vec()),
        (first + 32, 0u32.to_le_bytes().to_vec()),
        (first + 36, 3u32.to_le_bytes().to_vec()),
        (first + 40, 1.5f32.to_le_bytes().to_vec()),
        (first + 40, f32::NAN.to_le_bytes().to_vec()),
        (first + 40 + 8 + 8 + 4 + 8, (-1.0f32).to_le_bytes().to_vec()),
        (attr(&original, "compression").0, vec![3]),
        (attr(&original, "version").0, 2i32.to_le_bytes().to_vec()),
        (
            attr(&original, "dataWindow").0 + 8,
            i32::MAX.to_le_bytes().to_vec(),
        ),
        (attr(&original, "channels").0, vec![b'X']),
    ] {
        let mut corrupt = original.clone();
        corrupt[idx..idx + data.len()].copy_from_slice(&data);
        check(&corrupt);
    }
    check(&original[..original.len() - 1]);
    let zip = fs::read(fixture("matte.exr")).unwrap();
    let table = attr(&zip, "").0;
    let first = u64::from_le_bytes(zip[table..table + 8].try_into().unwrap()) as usize;
    let mut corrupt = zip.clone();
    corrupt[first + 40] ^= 0xff;
    check(&corrupt);
    let pts = fs::read(fixture("points.exr")).unwrap();
    let table = attr(&pts, "").0;
    let first = u64::from_le_bytes(pts[table..table + 8].try_into().unwrap()) as usize;
    assert!(u64::from_le_bytes(pts[first + 4..first + 12].try_into().unwrap()) < 64 * 4);
    let mut corrupt = pts.clone();
    corrupt[first + 28] ^= 0xff;
    check(&corrupt);
}
#[test]
fn registration_source_protection_and_explicit_arguments() {
    let d = Dir::new();
    let src = fixture("beauty.exr");
    let before = fs::read(&src).unwrap();
    assert!(flat(&src, &src).is_err());
    assert_eq!(fs::read(&src).unwrap(), before);
    let dst = d.path("new.exr");
    assert!(call(
        "merge_deep_exr",
        json!({"source_path":src,"other_path":fixture("points.exr"),"path":dst})
    )
    .unwrap_err()
    .contains("differ"));
    assert!(call(
        "flatten_deep_exr",
        json!({"source_path":src,"path":dst,"other_path":src})
    )
    .is_err());
    assert!(!dst.exists());
}
#[test]
fn session_sample_pixel_and_memory_limits_fail_closed() {
    let d = Dir::new();
    let out = d.path("out.exr");
    let src = fixture("beauty.exr");
    for which in 0..3 {
        let mut session = Session::new();
        match which {
            0 => session.resource_limits.max_samples = 2,
            1 => session.resource_limits.max_pixels = 5,
            _ => session.resource_limits.memory_bytes = 1024,
        }
        assert!(dispatch(
            &mut session,
            "flatten_deep_exr",
            &json!({"source_path":src,"path":out})
        )
        .is_err());
        assert!(!out.exists());
    }
}
#[test]
fn disagreeing_standard_camera_or_color_identifiers_refuse_merge() {
    let d = Dir::new();
    let src = fixture("beauty.exr");
    let b = fs::read(fixture("matte.exr")).unwrap();
    for (key, tag) in [
        ("worldToCamera", 0_u8),
        ("worldToNDC", 0),
        ("colorInteropID", 1),
    ] {
        let mut changed = b.clone();
        let at = attr(&b, key).0;
        if tag == 1 {
            changed[at] = b'x';
        } else {
            changed[at..at + 4].copy_from_slice(&7.0f32.to_le_bytes());
        }
        let alt = d.path("other.exr");
        fs::write(&alt, changed).unwrap();
        let dest = d.path("refused.exr");
        assert!(call(
            "merge_deep_exr",
            json!({"source_path":src,"other_path":alt,"path":dest})
        )
        .unwrap_err()
        .contains("differ"));
        assert!(!dest.exists());
    }
}

#[test]
fn deep_to_flat_to_kimo_plate_is_explicit_about_association() {
    let d = Dir::new();
    let input = d.path("associated.exr");
    let kimo = d.path("kimo.exr");
    let extract = || {
        call(
            "extract_exr_channels",
            json!({"source_path":input,"path":kimo,"part_index":0,"channels":{"r":"R","g":"G","b":"B","a":"A"},"domain":"color","alpha_mode":"associated"}),
        )
    };
    flat(&fixture("points.exr"), &input).unwrap();
    let v = extract().unwrap();
    assert_eq!(v["alpha"], "straight");
    let frame = pixels(&kimo);
    assert_eq!(&frame[64..], &[[0.; 4]; 64]);
    let alpha = 1e-20f32;
    for p in &frame[..64] {
        assert_eq!(*p, [-3. / alpha, 4. / alpha, 6. / alpha, alpha]);
    }
    let prior = fs::read(&kimo).unwrap();
    flat(&fixture("beauty.exr"), &input).unwrap();
    let error = extract().unwrap_err();
    assert!(error.contains("zero alpha"), "{error}");
    assert_eq!(fs::read(&kimo).unwrap(), prior);
}
