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
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        Self::claim(&std::env::temp_dir(), stamp, &N)
    }
    fn claim(root: &Path, stamp: u128, sequence: &AtomicUsize) -> Self {
        // The sequence distinguishes concurrent calls in one process; the
        // exclusive create/retry also handles stale paths after PID/clock reuse.
        // Never open or remove a candidate directory we did not create.
        for _ in 0..64 {
            let p = root.join(format!(
                "kimo-deep-{}-{}-{stamp}",
                std::process::id(),
                sequence.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create deep EXR fixture directory: {e}"),
            }
        }
        panic!("cannot allocate unique deep EXR fixture directory")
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
#[test]
fn fixture_directory_claim_never_reuses_or_removes_existing_path() {
    let outer = Dir::new();
    let stamp = 7u128;
    let sequence = AtomicUsize::new(0);
    let stale = outer.path(&format!("kimo-deep-{}-0-{stamp}", std::process::id()));
    fs::create_dir(&stale).unwrap();
    let original = stale.join("existing.exr");
    fs::write(&original, b"untouched fixture").unwrap();
    {
        let next = Dir::claim(&outer.0, stamp, &sequence);
        assert_ne!(next.0, stale);
        assert!(next.0.is_dir());
        assert_eq!(fs::read(&original).unwrap(), b"untouched fixture");
    }
    assert_eq!(fs::read(&original).unwrap(), b"untouched fixture");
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

#[test]
fn multipart_selected_deep_parts_register_in_global_coordinates_and_alpha_only_holdout() {
    let d = Dir::new();
    let src = fixture("multipart.exr");
    let flat_out = d.path("flat.exr");
    // Existing file-order header inspection is the selection UI, not the
    // special parser's guess from a substring of a name.
    let info = call("inspect_float_media", json!({"path":src})).unwrap();
    assert_eq!(info["layers"][0]["part_name"], "object IDs (flat)");
    assert_eq!(info["layers"][1]["part_name"], "deep beauty");
    assert_eq!(info["layers"][2]["part_name"], "deep fog");
    assert_eq!(info["layers"][3]["part_name"], "alpha-only set");
    let selected = call(
        "flatten_deep_exr",
        json!({"source_path":src,"source_part_index":1,"path":flat_out}),
    )
    .unwrap();
    assert_eq!(selected["source_part_name"], "deep beauty");
    assert_eq!(selected["source_samples"], 5);
    let beauty = pixels(&flat_out);
    flat(&fixture("beauty.exr"), &flat_out).unwrap();
    assert_eq!(beauty, pixels(&flat_out));
    let merged = d.path("merged.exr");
    let status=call("merge_deep_exr",json!({"source_path":src,"source_part_index":1,"other_path":src,"other_part_index":2,"path":merged})).unwrap();
    assert_eq!(status["data_window"], json!([-2, 2, 1, 4]));
    assert_eq!(status["other_part_name"], "deep fog");
    flat(&merged, &flat_out).unwrap();
    approx(
        &pixels(&flat_out),
        &[
            [0.; 4],
            [0., 0., 8., 1.],
            [0., 0., 2., 0.5],
            [0.; 4],
            [3., -1.5, 0., 0.75],
            [1., 0., 0., 0.5],
            [11. / 6., 0., 4. / 3., 0.9375],
            [0.; 4],
            [-4., 6., 0., 0.],
            [0.; 4],
            [0.5, 2., 0., 1.],
            [0.; 4],
        ],
    );
    let held = d.path("held.exr");
    let status=call("holdout_deep_exr",json!({"source_path":src,"source_part_index":1,"holdout_path":src,"holdout_part_index":3,"path":held})).unwrap();
    assert_eq!(status["data_window"], json!([-2, 3, 1, 4]));
    approx(
        &pixels(&held),
        &[
            [2., -1., 0., 0.5],
            [1., 0., 0., 0.5],
            [0.; 4],
            [0.; 4],
            [-4., 6., 0., 0.],
            [0.; 4],
            [0.375, 1.5, 0., 0.75],
            [0.; 4],
        ],
    );
}

fn multipart_tables(mut file: &[u8]) -> (Vec<usize>, usize) {
    let len = file.len();
    file = &file[8..];
    let mut counts = Vec::new();
    while file[0] != 0 {
        while file[0] != 0 {
            let n = file.iter().position(|v| *v == 0).unwrap();
            let name = &file[..n];
            file = &file[n + 1..];
            let n = file.iter().position(|v| *v == 0).unwrap();
            file = &file[n + 1..];
            let l = u32::from_le_bytes(file[..4].try_into().unwrap()) as usize;
            file = &file[4..];
            if name == b"chunkCount" {
                counts.push(u32::from_le_bytes(file[..l].try_into().unwrap()) as usize);
            }
            file = &file[l..];
        }
        file = &file[1..];
    }
    (counts, len - file.len() + 1)
}

#[test]
fn refuse_ambiguous_or_cross_part_offsets_even_for_unselected_parts() {
    let d = Dir::new();
    let src = fixture("multipart.exr");
    let dest = d.path("master.exr");
    fs::write(&dest, b"previous master").unwrap();
    for selection in [
        Value::Null,
        json!(0),
        json!(4),
        json!(-1),
        json!(1.2),
        json!(3),
    ] {
        let mut q = json!({"source_path":src,"path":dest});
        if selection != Value::Null {
            q["source_part_index"] = selection;
        }
        assert!(call("flatten_deep_exr", q).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"previous master");
    }
    let raw = fs::read(&src).unwrap();
    let (counts, t) = multipart_tables(&raw);
    assert_eq!(counts, [1, 2, 2, 2]);
    let at =
        |i: usize| u64::from_le_bytes(raw[t + 8 * i..t + 8 * i + 8].try_into().unwrap()) as usize;
    let patches = [
        (t + 8, (at(3) as u64).to_le_bytes().to_vec()), // selected -> other deep
        (t + 8 * 3, (at(1) as u64).to_le_bytes().to_vec()), // unselected -> selected
        (at(0), 1u32.to_le_bytes().to_vec()),           // unselected flat part id
        (at(0) + 8, i32::MAX.to_le_bytes().to_vec()),   // unselected flat packed length
        (at(5) + 8, u64::MAX.to_le_bytes().to_vec()),   // unselected matte counts length
        (at(6) + 4, 88i32.to_le_bytes().to_vec()),      // unselected matte chunk y
        (at(3) + 24, u64::MAX.to_le_bytes().to_vec()),
    ]; // unselected deep raw size
    for (i, v) in patches {
        let mut bad = raw.clone();
        bad[i..i + v.len()].copy_from_slice(&v);
        let bad_file = d.path("malformed.exr");
        fs::write(&bad_file, bad).unwrap();
        assert!(call(
            "flatten_deep_exr",
            json!({"source_path":bad_file,"source_part_index":1,"path":dest})
        )
        .is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"previous master");
    }
}

#[test]
fn sdk_rle_compressed_and_malformed_runs() {
    let d = Dir::new();
    let src = fixture("points_rle.exr");
    let out = d.path("flat.exr");
    flat(&src, &out).unwrap();
    let rows = pixels(&out);
    assert_eq!(&rows[..64], &[[-3., 4., 6., 1e-20]; 64]);
    assert_eq!(&rows[64..], &[[0.; 4]; 64]);
    let raw = fs::read(src).unwrap();
    let t = attr(&raw, "").0;
    let first = u64::from_le_bytes(raw[t..t + 8].try_into().unwrap()) as usize;
    assert!(u64::from_le_bytes(raw[first + 4..first + 12].try_into().unwrap()) < 64 * 4);
    let bad = d.path("bad.exr");
    let previous = fs::read(&out).unwrap();
    // A corrupted count token either expands the wrong number of bytes or
    // produces an invalid cumulative count, so neither can become samples.
    let mut modified = raw.clone();
    modified[first + 28] = 127;
    fs::write(&bad, modified).unwrap();
    assert!(flat(&bad, &out).is_err());
    assert_eq!(fs::read(&out).unwrap(), previous);
}

#[test]
fn union_window_budget_refuses_distant_registered_overscan() {
    let d = Dir::new();
    let src = fixture("beauty.exr");
    let other = fixture("distant.exr");
    let out = d.path("flat.exr");
    // Each part alone has 6 data pixels and a valid small common display.
    flat(&other, &out).unwrap();
    let prev = fs::read(&out).unwrap();
    // Union bounding rectangle is wider than the engine's dimension bound.
    let error = call(
        "merge_deep_exr",
        json!({"source_path":src,"other_path":other,"path":out}),
    )
    .unwrap_err();
    assert!(error.contains("dimension limit"), "{error}");
    assert_eq!(fs::read(&out).unwrap(), prev);
}

// The SDK fixture contains deliberately unsorted distinct point samples.
fn tile_oracle(x: usize, y: usize, other: bool) -> [f32; 4] {
    let n = (y * 3 + x * 5) % 4;
    let mut p = [0.; 4];
    let mut t = 1.;
    for i in (0..n).rev() {
        let a = [0., 0.25, 0.5, 1.][(x + y + i + usize::from(other)) % 4];
        let rgba = [
            (x + 1) as f32 * if other { 0.5 } else { 2. } + i as f32,
            -((y + 1) as f32) * 0.5,
            3. - i as f32,
            a,
        ];
        for (out, v) in p.iter_mut().zip(rgba) {
            *out += t * v;
        }
        t *= 1. - a;
    }
    p
}
#[test]
fn tiles_none_rle_zips_match_scanline_and_separate_oracle() {
    let d = Dir::new();
    let dst = d.path("flat.exr");
    let want: Vec<_> = (0..5)
        .flat_map(|y| (0..7).map(move |x| tile_oracle(x, y, false)))
        .collect();
    flat(&fixture("tiles_scanline.exr"), &dst).unwrap();
    approx(&pixels(&dst), &want);
    let expected = fs::read(&dst).unwrap();
    for codec in ["tiles_none.exr", "tiles_rle.exr", "tiles_zip.exr"] {
        let r = flat(&fixture(codec), &dst).unwrap();
        assert_eq!(r["source_storage"], "deeptile");
        assert_eq!(r["source_samples"], 51);
        assert_eq!(r["data_window"], json!([-4, 3, 2, 7]));
        assert_eq!(r["display_window"], json!([-6, -2, 4, 9]));
        assert_eq!(fs::read(&dst).unwrap(), expected, "{codec}");
    }
}
#[test]
fn mixed_tile_scanline_part_merge_writes_real_tiles_and_registered_holdout() {
    let d = Dir::new();
    let src = fixture("tiles_multipart.exr");
    let merged = d.path("merged.exr");
    let dst = d.path("flat.exr");
    let info = call("inspect_float_media", json!({"path":src})).unwrap();
    assert_eq!(info["layers"][0]["part_name"], "flat tiled IDs");
    assert_eq!(info["layers"][1]["deep"], true);
    let args = json!({"source_path":src,"source_part_index":1,"other_path":src,"other_part_index":2,"tile_size":[3,4],"path":merged});
    let r = call("merge_deep_exr", args.clone()).unwrap();
    assert_eq!(r["format"], "deeptile");
    assert_eq!(r["tile_size"], json!([3, 4]));
    assert_eq!(r["source_storage"], "deeptile");
    assert_eq!(r["other_storage"], "deepscanline");
    assert_eq!(r["output_deep_samples"], 81);
    assert_eq!(r["data_window"], json!([-4, 2, 2, 7]));
    let bytes = fs::read(&merged).unwrap();
    let (at, n) = attr(&bytes, "type");
    assert_eq!(&bytes[at..at + n], b"deeptile");
    let (at, n) = attr(&bytes, "tiles");
    assert_eq!(n, 9);
    assert_eq!(&bytes[at..at + n], &[3, 0, 0, 0, 4, 0, 0, 0, 0]);
    assert_eq!(
        i32::from_le_bytes(
            bytes[attr(&bytes, "chunkCount").0..][..4]
                .try_into()
                .unwrap()
        ),
        6
    );
    flat(&merged, &dst).unwrap();
    let got = pixels(&dst);
    let mut expected = Vec::new();
    let mut holdout = Vec::new();
    for y in 0..6 {
        for x in 0..7 {
            let a = if y >= 1 {
                tile_oracle(x, y - 1, false)
            } else {
                [0.; 4]
            };
            let b = if y < 4 && x >= 2 {
                tile_oracle(x - 2, y, true)
            } else {
                [0.; 4]
            };
            expected.push(std::array::from_fn(|i| a[i] + (1. - a[3]) * b[i]));
            let matte = if y < 4 && x >= 2 {
                [0., 0.25, 0.5, 1.][(x - 2 + y) % 4]
            } else {
                0.
            };
            holdout.push(a.map(|v| v * (1. - matte)));
        }
    }
    approx(&got, &expected);
    let prev = fs::read(&merged).unwrap();
    // Repeat output with identical options must be byte-deterministic,
    // including the padding at every clipped edge.
    call("merge_deep_exr", args).unwrap();
    assert_eq!(fs::read(&merged).unwrap(), prev);
    let held = d.path("held.exr");
    call("holdout_deep_exr",json!({"source_path":src,"source_part_index":1,"holdout_path":src,"holdout_part_index":3,"path":held})).unwrap();
    approx(&pixels(&held), &holdout);
}
#[test]
fn malformed_tile_coords_counts_levels_and_padding_are_handled_before_publication() {
    let d = Dir::new();
    let src = fixture("tiles_none.exr");
    let dst = d.path("master.exr");
    flat(&src, &dst).unwrap();
    let expected = fs::read(&dst).unwrap();
    let raw = fs::read(&src).unwrap();
    let table = attr(&raw, "").0;
    let offset = |i: usize| {
        u64::from_le_bytes(raw[table + i * 8..table + i * 8 + 8].try_into().unwrap()) as usize
    };
    let first = offset(0);
    let edge = offset(2);
    let tiles = attr(&raw, "tiles").0;
    assert_eq!(
        (
            i32::from_le_bytes(raw[edge..edge + 4].try_into().unwrap()),
            i32::from_le_bytes(raw[edge + 4..edge + 8].try_into().unwrap())
        ),
        (2, 0)
    );
    // Right border of 3x2 tile has one real pixel per row (two count
    // words); nominal table has six, so corruption of trailing padding
    // is not corruption of any sample.
    let mut padded = raw.clone();
    padded[edge + 40 + 8..edge + 40 + 24].fill(0xff);
    let bad = d.path("changed.exr");
    fs::write(&bad, padded).unwrap();
    flat(&bad, &dst).unwrap();
    assert_eq!(fs::read(&dst).unwrap(), expected);
    for (i, v) in [
        (tiles, 0u32.to_le_bytes().to_vec()),
        (tiles + 8, vec![1]), // zero tile size / mipmap
        (table + 8, (first as u64).to_le_bytes().to_vec()), // duplicate tile offset
        (first, 2i32.to_le_bytes().to_vec()),
        (first + 8, 1i32.to_le_bytes().to_vec()), // wrong tile/level
        (first + 16, u64::MAX.to_le_bytes().to_vec()),
        (first + 24, u64::MAX.to_le_bytes().to_vec()),
        (first + 32, u64::MAX.to_le_bytes().to_vec()),
        (edge + 40, 4097u32.to_le_bytes().to_vec()), // real count outside limit
        (edge + 40 + 4, 0u32.to_le_bytes().to_vec()), // known nonzero valid edge row becomes missing
    ] {
        let mut corrupt = raw.clone();
        corrupt[i..i + v.len()].copy_from_slice(&v);
        fs::write(&bad, corrupt).unwrap();
        assert!(flat(&bad, &dst).is_err(), "corruption at {i}");
        assert_eq!(fs::read(&dst).unwrap(), expected);
    }
    for (file, token) in [("tiles_rle.exr", 127u8), ("tiles_zip.exr", 0xff)] {
        let b = fs::read(fixture(file)).unwrap();
        let t = attr(&b, "").0;
        let o = u64::from_le_bytes(b[t..t + 8].try_into().unwrap()) as usize;
        let packed_count = u64::from_le_bytes(b[o + 16..o + 24].try_into().unwrap()) as usize;
        let packed_data = u64::from_le_bytes(b[o + 24..o + 32].try_into().unwrap());
        let raw_data = u64::from_le_bytes(b[o + 32..o + 40].try_into().unwrap());
        assert!(
            packed_data < raw_data,
            "fixture must compress real pixel bytes"
        );
        for at in [o + 40, o + 40 + packed_count] {
            let mut corrupt = b.clone();
            corrupt[at] = token;
            fs::write(&bad, corrupt).unwrap();
            assert!(
                flat(&bad, &dst).is_err(),
                "{file}: malformed compressed token"
            );
            assert_eq!(fs::read(&dst).unwrap(), expected);
        }
    }
    let multi = fs::read(fixture("tiles_multipart.exr")).unwrap();
    let (counts, t) = multipart_tables(&multi);
    assert_eq!(counts.len(), 4);
    let at =
        |i: usize| u64::from_le_bytes(multi[t + 8 * i..t + 8 * i + 8].try_into().unwrap()) as usize;
    let beauty = counts[0];
    for (i, v) in [
        (t + 8 * beauty, (at(0) as u64).to_le_bytes().to_vec()), // selected deep tile redirects to flat sibling
        (at(0) + 4, 99i32.to_le_bytes().to_vec()),               // unselected flat tile coordinate
        (at(0) + 20, i32::MAX.to_le_bytes().to_vec()),           // unselected flat packed size
    ] {
        let mut corrupt = multi.clone();
        corrupt[i..i + v.len()].copy_from_slice(&v);
        fs::write(&bad, corrupt).unwrap();
        assert!(call(
            "flatten_deep_exr",
            json!({"source_path":bad,"source_part_index":1,"path":dst})
        )
        .is_err());
        assert_eq!(fs::read(&dst).unwrap(), expected);
    }
}
#[test]
fn tile_admission_limits_and_output_options_fail_closed() {
    let d = Dir::new();
    let src = fixture("tiles_none.exr");
    let dst = d.path("master.exr");
    fs::write(&dst, b"previous master").unwrap();
    for size in [
        json!([0, 3]),
        json!([1025, 1]),
        json!([2.5, 4]),
        json!([3]),
        json!("3x4"),
    ] {
        assert!(call(
            "merge_deep_exr",
            json!({"source_path":src,"other_path":src,"tile_size":size,"path":dst})
        )
        .is_err());
        assert_eq!(fs::read(&dst).unwrap(), b"previous master");
    }
    assert!(call(
        "flatten_deep_exr",
        json!({"source_path":src,"tile_size":[3,4],"path":dst})
    )
    .is_err());
    let mut session = Session::new();
    session.resource_limits.memory_bytes = (8 << 20) + 2400;
    let e = dispatch(
        &mut session,
        "flatten_deep_exr",
        &json!({"source_path":src,"path":dst}),
    )
    .unwrap_err();
    assert!(e.contains("strip exceeds"), "{e}");
    assert_eq!(fs::read(&dst).unwrap(), b"previous master");
}

fn routed(layer: &str) -> Value {
    json!({"r":format!("{layer}.R"),"g":format!("{layer}.G"),"b":format!("{layer}.B"),"a":format!("{layer}.A")})
}
#[test]
fn explicit_layered_pass_route_inherits_shared_header_and_skips_only_requested_aovs() {
    let d = Dir::new();
    let src = fixture("layered_deep.exr");
    let dst = d.path("flat.exr");
    let expected_path = d.path("reference.exr");
    flat(&fixture("beauty.exr"), &expected_path).unwrap();
    // No implicit suffix matching, no silent dropped UINT/utility/AOV fields.
    assert!(call(
        "flatten_deep_exr",
        json!({"source_path":src,"source_part_index":1,"path":dst})
    )
    .is_err());
    assert!(!dst.exists());
    let a=call("flatten_deep_exr",json!({"source_path":src,"source_part_index":1,"source_channels":routed("beauty"),"path":dst})).unwrap();
    assert_eq!(a["source_ignored_channels"], 30);
    assert_eq!(a["source_channels"]["r"], "beauty.R");
    assert_eq!(a["source_channels"]["z"], "Z");
    assert_eq!(a["source_channels"]["z_back"], "ZBack");
    let original = pixels(&expected_path);
    assert_eq!(pixels(&dst), original);
    let bytes = fs::read(&dst).unwrap();
    assert_eq!(attr(&bytes, "chromaticities").1, 32);
    assert_eq!(attr(&bytes, "timeCode").1, 8);
    call("flatten_deep_exr",json!({"source_path":src,"source_part_index":1,"source_channels":routed("lighting"),"path":dst})).unwrap();
    approx(
        &pixels(&dst),
        &original
            .iter()
            .map(|p| [2. * p[0], 2. * p[1], 2. * p[2], p[3]])
            .collect::<Vec<_>>(),
    );
    let merged = d.path("merged.exr");
    let tiled = fixture("layered_deep_tiles.exr");
    let r=call("merge_deep_exr",json!({"source_path":tiled,"source_part_index":1,"source_channels":routed("beauty"),"other_path":tiled,"other_part_index":2,"other_channels":routed("beauty"),"tile_size":[2,1],"path":merged})).unwrap();
    assert_eq!(r["source_storage"], "deeptile");
    assert_eq!(r["output_deep_samples"], 10);
    assert_eq!(r["other_ignored_channels"], 30);
    flat(&merged, &dst).unwrap();
    approx(
        &pixels(&dst),
        &[
            [2., -1., 4., 1.],
            [0.75, 0., 1.5, 0.75],
            [0.; 4],
            [-4., 6., 0., 0.],
            [11. / 6., 0., 4. / 3., 0.9375],
            [0.5, 2., 0., 1.],
        ],
    );
    let r=call("holdout_deep_exr",json!({"source_path":tiled,"source_part_index":1,"source_channels":routed("beauty"),"holdout_path":tiled,"holdout_part_index":3,"holdout_channels":{"a":"coverage.A"},"path":dst})).unwrap();
    assert_eq!(r["other_storage"], "deeptile");
    assert_eq!(r["other_ignored_channels"], 26);
    approx(
        &pixels(&dst),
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

fn header_attr_in_part(bytes: &[u8], id: usize, key: &str) -> usize {
    let mut i = 8;
    for part in 0..=id {
        while bytes[i] != 0 {
            let n = bytes[i..].iter().position(|v| *v == 0).unwrap();
            let name = &bytes[i..i + n];
            i += n + 1;
            i += bytes[i..].iter().position(|v| *v == 0).unwrap() + 1;
            let l = u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
            i += 4;
            if part == id && name == key.as_bytes() {
                return i;
            }
            i += l;
        }
        i += 1;
    }
    panic!("attribute {key} absent from part {id}")
}

#[test]
fn conflicting_shared_multipart_attributes_and_frame_labels_fail_closed() {
    let d = Dir::new();
    let src = fixture("layered_deep.exr");
    let dst = d.path("master.exr");
    let bad = d.path("bad.exr");
    fs::write(&dst, b"published master").unwrap();
    let raw = fs::read(&src).unwrap();
    for (part, attr, value) in [
        (0, "pixelAspectRatio", 2.0f32.to_le_bytes()),
        (2, "chromaticities", 0.1f32.to_le_bytes()),
        (3, "timeCode", 0u32.to_le_bytes()),
    ] {
        let mut bytes = raw.clone();
        let at = header_attr_in_part(&bytes, part, attr);
        bytes[at..at + 4].copy_from_slice(&value);
        fs::write(&bad, bytes).unwrap();
        let e=call("flatten_deep_exr",json!({"source_path":bad,"source_part_index":1,"source_channels":routed("beauty"),"path":dst})).unwrap_err();
        assert!(e.contains("multipart"), "{e}");
        assert_eq!(fs::read(&dst).unwrap(), b"published master");
    }
    // Internally consistent multipart, but its shared timecode disagrees with
    // the original plate. Do not composite different frame labels silently.
    let mut different = raw.clone();
    for id in [0, 3] {
        let at = header_attr_in_part(&different, id, "timeCode");
        different[at] ^= 1;
    }
    fs::write(&bad, different).unwrap();
    call("flatten_deep_exr",json!({"source_path":bad,"source_part_index":1,"source_channels":routed("beauty"),"path":d.path("valid.exr")})).unwrap();
    let e=call("merge_deep_exr",json!({"source_path":src,"source_part_index":1,"source_channels":routed("beauty"),"other_path":bad,"other_part_index":1,"other_channels":routed("beauty"),"path":dst})).unwrap_err();
    assert!(e.contains("timeCode"), "{e}");
    assert_eq!(fs::read(&dst).unwrap(), b"published master");
}

#[test]
fn malformed_routes_and_raw_byte_budget_refuse_before_publication() {
    let d = Dir::new();
    let src = fixture("layered_deep.exr");
    let dst = d.path("master.exr");
    fs::write(&dst, b"published master").unwrap();
    let mut bad = vec![
        json!({"r":"beauty.R","a":"beauty.A"}),
        json!({"r":"beauty.R","g":"beauty.G","b":"beauty.B","a":"beauty.A","z":"Z"}),
    ];
    for r in ["Z", "object.ID", "utility.nan", "missing.R", "beauty.G"] {
        let mut route = routed("beauty");
        route["r"] = json!(r);
        bad.push(route);
    }
    for route in bad {
        assert!(
            call(
                "flatten_deep_exr",
                json!({"source_path":src,"source_part_index":1,"source_channels":route,"path":dst})
            )
            .is_err(),
            "{route}"
        );
        assert_eq!(fs::read(&dst).unwrap(), b"published master");
    }
    // 36 channels create far more decompressed bytes per sample than the
    // prior RGBAZ cap. This request fits the sample count but not byte budget.
    let mut ss = Session::new();
    ss.resource_limits.memory_bytes = (8 << 20) + 1536;
    let e=dispatch(&mut ss,"flatten_deep_exr",&json!({"source_path":src,"source_part_index":1,"source_channels":routed("beauty"),"path":dst})).unwrap_err();
    assert!(e.contains("decoded-byte limit"), "{e}");
    assert_eq!(fs::read(&dst).unwrap(), b"published master");
}

fn stack_input(src: &Path, part: usize) -> Value {
    json!({"source_path":src,"part_index":part})
}
fn stack_flat_expected() -> [[f32; 4]; 6] {
    [
        [1., 2., 3., 1.],
        [3., 1., 2., 0.],
        [3., -1.5, 2., 1.],
        [0.; 4],
        [7. / 12., 7. / 6., 7. / 4., 0.875],
        [0.; 4],
    ]
}
#[test]
fn original_multiplate_stack_preserves_opaque_multiplicity_and_signed_emission() {
    let d = Dir::new();
    let src = fixture("stack.exr");
    let direct = d.path("direct.exr");
    let merged = d.path("merged.exr");
    let from_merged = d.path("from_merged.exr");
    let plates: Vec<_> = (0..3).map(|i| stack_input(&src, i)).collect();
    let r = call("flatten_deep_stack", json!({"plates":plates,"path":direct})).unwrap();
    assert_eq!(r["input_samples"], 11);
    assert_eq!(r["intermediate_deep_writes"], 0);
    assert_eq!(r["beauty_count"], 3);
    assert_eq!(r["holdout_count"], 0);
    assert_eq!(r["inputs"][0]["storage"], "deeptile");
    assert_eq!(r["inputs"][1]["storage"], "deepscanline");
    assert_eq!(r["data_window"], json!([-2, 3, 0, 4]));
    approx(&pixels(&direct), &stack_flat_expected());
    let r = call(
        "merge_deep_stack",
        json!({"plates":plates,"path":merged,"tile_size":[2,1]}),
    )
    .unwrap();
    assert_eq!(r["format"], "deeptile");
    assert_eq!(r["output_deep_samples"], 7);
    flat(&merged, &from_merged).unwrap();
    approx(&pixels(&from_merged), &stack_flat_expected());
    let reverse = d.path("reverse.exr");
    let reversed: Vec<_> = plates.iter().rev().cloned().collect();
    call(
        "merge_deep_stack",
        json!({"plates":reversed,"path":reverse,"tile_size":[2,1]}),
    )
    .unwrap();
    assert_eq!(fs::read(&reverse).unwrap(), fs::read(&merged).unwrap());

    // Pairwise deep writes lose the count of the original perfectly opaque
    // coincident samples. This is the historic mathematical limitation, not
    // a new failure: direct stack composition solves it before the write.
    let pair = d.path("pair.exr");
    let pair2 = d.path("pair2.exr");
    call("merge_deep_exr",json!({"source_path":src,"source_part_index":0,"other_path":src,"other_part_index":1,"path":pair})).unwrap();
    call(
        "merge_deep_exr",
        json!({"source_path":pair,"other_path":src,"other_part_index":2,"path":pair2}),
    )
    .unwrap();
    flat(&pair2, &from_merged).unwrap();
    assert_eq!(pixels(&from_merged)[0], [0.75, 1.5, 4.5, 1.]);
}
#[test]
fn two_holdouts_integrate_through_original_stack_not_sequential_flat_masks() {
    let d = Dir::new();
    let src = fixture("stack.exr");
    let dst = d.path("held.exr");
    let plates: Vec<_> = (0..3).map(|i| stack_input(&src, i)).collect();
    let holdouts: Vec<_> = (3..5).map(|i| stack_input(&src, i)).collect();
    let r = call(
        "flatten_deep_stack",
        json!({"plates":plates,"holdouts":holdouts,"path":dst}),
    )
    .unwrap();
    assert_eq!(r["input_samples"], 15);
    assert_eq!(r["holdout_count"], 2);
    assert_eq!(r["inputs"][3]["role"], "holdout");
    let mut expected = stack_flat_expected();
    expected[1] = [3.5, -0.875, 1., 0.];
    // Beauty volume first half emits [2,-1,0,.5]; the first
    // occluder hides half of its back half; the second occluder
    // additionally attenuates the opaque blue point behind it.
    expected[2] = [2.5, -1.25, 0.75, 0.71875];
    approx(&pixels(&dst), &expected);
    let rev_plates: Vec<_> = plates.into_iter().rev().collect();
    let rev_holds: Vec<_> = holdouts.into_iter().rev().collect();
    call(
        "flatten_deep_stack",
        json!({"plates":rev_plates,"holdouts":rev_holds,"path":dst}),
    )
    .unwrap();
    approx(&pixels(&dst), &expected);
}
#[test]
fn stack_explicit_routes_and_registered_union() {
    let d = Dir::new();
    let src = fixture("layered_deep_tiles.exr");
    let dst = d.path("held.exr");
    let r = call(
        "flatten_deep_stack",
        json!({
            "plates":[{"source_path":src,"part_index":1,"channels":routed("beauty")}],
            "holdouts":[{"source_path":src,"part_index":3,"channels":{"a":"coverage.A"}}],
            "path":dst
        }),
    )
    .unwrap();
    assert_eq!(r["inputs"][0]["ignored_channels"], 30);
    assert_eq!(r["inputs"][1]["ignored_channels"], 26);
    assert_eq!(r["inputs"][0]["channels"]["r"], "beauty.R");
    let old = d.path("old.exr");
    call("holdout_deep_exr",json!({"source_path":src,"source_part_index":1,"source_channels":routed("beauty"),"holdout_path":src,"holdout_part_index":3,"holdout_channels":{"a":"coverage.A"},"path":old})).unwrap();
    assert_eq!(fs::read(&old).unwrap(), fs::read(&dst).unwrap());
    // No implicit movement or interpolation across different data windows.
    let multi = fixture("multipart.exr");
    call(
        "flatten_deep_stack",
        json!({"plates":[stack_input(&multi,1),stack_input(&multi,2)],"path":dst}),
    )
    .unwrap();
    let merged = d.path("merged.exr");
    call("merge_deep_exr",json!({"source_path":multi,"source_part_index":1,"other_path":multi,"other_part_index":2,"path":merged})).unwrap();
    flat(&merged, &old).unwrap();
    approx(&pixels(&dst), &pixels(&old));
}
#[test]
fn stack_invalid_request_and_aggregate_admission_preserve_prior_master() {
    let d = Dir::new();
    let src = fixture("stack.exr");
    let dst = d.path("master.exr");
    fs::write(&dst, b"prior master").unwrap();
    let plates: Vec<_> = (0..3).map(|i| stack_input(&src, i)).collect();
    let many = vec![stack_input(&src, 0); 17];
    for (op, query) in [
        ("merge_deep_stack", json!({"plates":[],"path":dst})),
        ("flatten_deep_stack", json!({"plates":many,"path":dst})),
        (
            "merge_deep_stack",
            json!({"plates":plates,"holdouts":[stack_input(&src,3)],"path":dst}),
        ),
        (
            "flatten_deep_stack",
            json!({"plates":plates,"tile_size":[2,1],"path":dst}),
        ),
        (
            "flatten_deep_stack",
            json!({"plates":[{"source_path":src}],"path":dst}),
        ),
        (
            "flatten_deep_stack",
            json!({"plates":[{"source_path":src,"part_index":5}],"path":dst}),
        ),
        (
            "flatten_deep_stack",
            json!({"plates":[{"source_path":src,"part_index":0,"unexpected":1}],"path":dst}),
        ),
    ] {
        assert!(call(op, query).is_err());
        assert_eq!(fs::read(&dst).unwrap(), b"prior master");
    }
    let original = fs::read(&src).unwrap();
    assert!(call("flatten_deep_stack", json!({"plates":plates,"path":src})).is_err());
    assert_eq!(fs::read(&src).unwrap(), original);
    // Each selected part has <=4 samples, and every sibling also fits.
    // Total 11 original samples, however, cannot fit the 5-sample cap.
    let mut ss = Session::new();
    ss.resource_limits.max_samples = 5;
    let query = json!({"plates":plates,"path":dst});
    let e = dispatch(&mut ss, "flatten_deep_stack", &query).unwrap_err();
    assert!(e.contains("aggregate deep stack samples"), "{e}");
    assert_eq!(fs::read(&dst).unwrap(), b"prior master");
    // Each small input separately fits the same memory ceiling. Their
    // combined row/strip plans require more heap than this operation owns.
    ss.resource_limits.max_samples = 100;
    ss.resource_limits.memory_bytes = 16 << 20;
    let e = dispatch(&mut ss, "flatten_deep_stack", &query).unwrap_err();
    assert!(e.contains("memory"), "{e}");
    assert_eq!(fs::read(&dst).unwrap(), b"prior master");
}

#[test]
fn stack_frame_labels_cannot_conflict_when_first_beauty_is_untagged() {
    let d = Dir::new();
    let untagged = fixture("stack.exr");
    let tagged = fixture("stack_tagged.exr");
    let different = d.path("different.exr");
    let dst = d.path("master.exr");
    let mut bytes = fs::read(&tagged).unwrap();
    // Alter every shared timeCode consistently within this multipart, so
    // each file alone is valid. A pair of labels disagrees across files.
    for i in 0..5 {
        let off = header_attr_in_part(&bytes, i, "timeCode");
        bytes[off] ^= 1;
    }
    fs::write(&different, bytes).unwrap();
    let plates = [stack_input(&untagged, 0), stack_input(&tagged, 1)];
    call("flatten_deep_stack", json!({"plates":plates,"path":dst})).unwrap();
    let prior = fs::read(&dst).unwrap();
    let e = call(
        "flatten_deep_stack",
        json!({"plates":[plates[0],plates[1],stack_input(&different,2)],"path":dst}),
    )
    .unwrap_err();
    assert!(e.contains("timeCode"), "{e}");
    assert_eq!(fs::read(&dst).unwrap(), prior);
    // Same rule applies even when the conflicting label came only from an
    // alpha/depth holdout, not a selected beauty color pass.
    let e = call(
        "flatten_deep_stack",
        json!({"plates":plates,"holdouts":[stack_input(&different,3)],"path":dst}),
    )
    .unwrap_err();
    assert!(e.contains("timeCode"), "{e}");
    assert_eq!(fs::read(&dst).unwrap(), prior);
}

// Independent tiny reader of Kimo's UNCOMPRESSED float32 output scanlines.
// Deliberately bypasses the production deep reader and its sorting/flattening
// so a hidden sample-order or multiplicity loss would be caught.
fn raw_deep_scan(path: &Path, w: usize, h: usize, channels: usize) -> Vec<Vec<Vec<f32>>> {
    let bytes = fs::read(path).unwrap();
    let (at, len) = attr(&bytes, "type");
    assert_eq!(&bytes[at..at + len], b"deepscanline");
    assert_eq!(bytes[attr(&bytes, "compression").0], 0);
    let table = attr(&bytes, "").0;
    let u32at = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
    let u64at = |i| u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap()) as usize;
    let mut pixels = Vec::new();
    for y in 0..h {
        let off = u64at(table + y * 8);
        assert_eq!(u64at(off + 4), w * 4);
        let raw = u64at(off + 12);
        assert_eq!(u64at(off + 20), raw);
        let total = u32at(off + 28 + (w - 1) * 4);
        assert_eq!(raw, total * channels * 4);
        let source = off + 28 + w * 4;
        let mut start = 0;
        for x in 0..w {
            let end = u32at(off + 28 + x * 4);
            let samples = (start..end)
                .map(|i| {
                    (0..channels)
                        .map(|c| {
                            let a = source + (c * total + i) * 4;
                            f32::from_le_bytes(bytes[a..a + 4].try_into().unwrap())
                        })
                        .collect()
                })
                .collect();
            pixels.push(samples);
            start = end;
        }
    }
    pixels
}
#[test]
fn registered_crop_pad_copies_original_samples_and_order_without_tidy() {
    let d = Dir::new();
    let src = fixture("subset.exr");
    let scan = d.path("crop.exr");
    let tiled = d.path("crop_tile.exr");
    let query =
        json!({"source_path":src,"source_part_index":0,"data_window":[-3,3,0,5],"path":scan});
    let r = call("subset_deep_exr", query.clone()).unwrap();
    assert_eq!(r["source_samples"], 12);
    assert_eq!(r["output_deep_samples"], 10);
    assert_eq!(r["spatially_removed_samples"], 2);
    assert_eq!(r["depth_removed_samples"], 0);
    assert_eq!(r["clipped_volume_samples"], 0);
    assert_eq!(r["data_window"], json!([-3, 3, 0, 5]));
    assert_eq!(r["display_window"], json!([-4, 0, 1, 5]));
    let original = raw_deep_scan(&scan, 4, 3, 6);
    assert!(original[0].is_empty());
    assert!(original[11].is_empty());
    // Byte order by channel is A,B,G,R,Z,ZBack. The original source
    // list intentionally is unsorted; it must not be flattened or tidied.
    assert_eq!(
        original[2],
        vec![
            vec![0., 0., 6., -4., 1., 1.],
            vec![1., 0., 1., 0., 3., 3.],
            vec![0.25, 3., 0., 0., 2., 2.],
            vec![0.5, 0., 0., 1., 0., 0.],
        ]
    );
    // Two exact coincident opaque points survive independently.
    assert_eq!(original[5][0], vec![1., 0., 0., 3., 2., 2.]);
    assert_eq!(original[5][1], vec![1., 0., 6., 0., 2., 2.]);
    let mut q = query;
    q["path"] = json!(tiled);
    q["tile_size"] = json!([3, 2]);
    call("subset_deep_exr", q).unwrap();
    let a = d.path("a.exr");
    let b = d.path("b.exr");
    flat(&scan, &a).unwrap();
    flat(&tiled, &b).unwrap();
    assert_eq!(fs::read(a).unwrap(), fs::read(b).unwrap());
    let bytes = fs::read(&tiled).unwrap();
    assert_eq!(attr(&bytes, "chromaticities").1, 32);
    assert_eq!(attr(&bytes, "timeCode").1, 8);
    assert_eq!(attr(&bytes, "worldToCamera").1, 64);
}
#[test]
fn physical_slab_preserves_optical_density_emission_and_half_open_points() {
    let d = Dir::new();
    let src = fixture("subset.exr");
    let slab = d.path("slab.exr");
    let out = d.path("flat.exr");
    let r = call(
        "subset_deep_exr",
        json!({"source_path":src,"source_part_index":0,"depth_range":[1,3],"path":slab}),
    )
    .unwrap();
    assert_eq!(r["output_deep_samples"], 8);
    assert_eq!(r["depth_removed_samples"], 4);
    assert_eq!(r["clipped_volume_samples"], 4);
    assert_eq!(r["spatially_removed_samples"], 0);
    let actual = raw_deep_scan(&slab, 4, 2, 6);
    assert_eq!(actual[0][0], vec![0.5, 4. / 3., -1., 2., 1., 3.]);
    assert_eq!(
        actual[1],
        vec![
            vec![0., 0., 6., -4., 1., 1.],
            vec![0.25, 3., 0., 0., 2., 2.]
        ]
    );
    assert_eq!(actual[2][0], vec![0., 1., -2., 4., 1., 3.]);
    assert_eq!(actual[3][0], vec![1., -2., 1., 3., 1., 3.]);
    assert_eq!(actual[4].len(), 2);
    // A naive 1-pow(1-a,f) would cancel the tiny positive opacity.
    assert!((actual[5][0][0] - 5e-21).abs() < 1e-27);
    assert_eq!(actual[5][0][1..], [2., 1., -1.5, 1., 3.]);
    assert!(actual[7].is_empty());
    flat(&slab, &out).unwrap();
    approx(
        &pixels(&out),
        &[
            [2., -1., 4. / 3., 0.5],
            [-4., 6., 3., 0.25],
            [4., -2., 1., 0.],
            [3., 1., -2., 1.],
            [1.5, 3., 0., 1.],
            [-1.5, 1., 2., 5e-21],
            [0.; 4],
            [0.; 4],
        ],
    );
    // Real A/Z/ZBack output, not a synthetic RGBA conversion. Verify a
    // subsequent deep occlusion operation can consume it as a physical matte.
    let matte = d.path("matte.exr");
    let mt = d.path("matte_tile.exr");
    let r=call("subset_deep_exr",json!({"source_path":src,"source_part_index":1,"role":"holdout","depth_range":[1,3],"path":matte})).unwrap();
    assert_eq!(r["output_channels"], json!(["A", "Z", "ZBack"]));
    assert_eq!(r["output_deep_samples"], 2);
    assert_eq!(r["clipped_volume_samples"], 1);
    let values = raw_deep_scan(&matte, 4, 2, 3);
    assert_eq!(values[0][0], vec![0.5, 1., 3.]);
    assert_eq!(values[2][0], vec![0.5, 2., 2.]);
    call("subset_deep_exr",json!({"source_path":src,"source_part_index":1,"role":"holdout","depth_range":[1,3],"tile_size":[3,2],"path":mt})).unwrap();
    let held = d.path("held.exr");
    let held2 = d.path("held2.exr");
    for (m, p) in [(&matte, &held), (&mt, &held2)] {
        call(
            "holdout_deep_exr",
            json!({"source_path":slab,"holdout_path":m,"path":p}),
        )
        .unwrap();
        let px = pixels(p);
        approx(
            &[px[0], px[2]],
            &[[1.5, -0.75, 1., 0.375], [3., -1.5, 0.75, 0.]],
        );
    }
    assert_eq!(fs::read(held).unwrap(), fs::read(held2).unwrap());
}
#[test]
fn subset_disjoint_padding_routes_and_selected_sample_limits() {
    let d = Dir::new();
    let src = fixture("subset.exr");
    let dst = d.path("empty.exr");
    let out = d.path("flat.exr");
    for window in [
        [100, 100, 100, 100],
        [-100, -100, -100, -100],
        [90_000_000, 90_000_000, 90_000_000, 90_000_000],
    ] {
        let r = call(
            "subset_deep_exr",
            json!({"source_path":src,"source_part_index":0,"data_window":window,"path":dst}),
        )
        .unwrap();
        assert_eq!(r["source_samples"], 12);
        assert_eq!(r["output_deep_samples"], 0);
        assert_eq!(r["spatially_removed_samples"], 12);
        assert!(raw_deep_scan(&dst, 1, 1, 6)[0].is_empty());
        if window[0] != 90_000_000 {
            flat(&dst, &out).unwrap();
            assert_eq!(pixels(&out), [[0.; 4]]);
        }
    }
    let src = fixture("layered_deep_tiles.exr");
    let r=call("subset_deep_exr",json!({"source_path":src,"source_part_index":1,"source_channels":routed("beauty"),"path":dst})).unwrap();
    assert_eq!(r["source_ignored_channels"], 30);
    assert_eq!(r["output_deep_samples"], 5);
    let r=call("subset_deep_exr",json!({"source_path":src,"source_part_index":3,"role":"holdout","source_channels":{"a":"coverage.A"},"path":dst})).unwrap();
    assert_eq!(r["source_ignored_channels"], 26);
    assert_eq!(r["output_deep_samples"], 4);
    assert_eq!(r["output_channels"], json!(["A", "Z", "ZBack"]));
}
#[test]
fn crop_cannot_hide_malformed_discarded_rows_or_overwrite_master() {
    let d = Dir::new();
    let src = fixture("beauty.exr");
    let bad = d.path("bad.exr");
    let dst = d.path("master.exr");
    fs::write(&dst, b"previous master").unwrap();
    let original = fs::read(&src).unwrap();
    let table = attr(&original, "").0;
    // Malform opacity in either selected source row. Crop the other row:
    // validation must still read the discarded data and refuse publication.
    for i in 0..2 {
        let off = u64::from_le_bytes(
            original[table + i * 8..table + i * 8 + 8]
                .try_into()
                .unwrap(),
        ) as usize;
        let mut raw = original.clone();
        raw[off + 40..off + 44].copy_from_slice(&f32::NAN.to_le_bytes());
        fs::write(&bad, raw).unwrap();
        let y = 4 - i as i32;
        let e = call(
            "subset_deep_exr",
            json!({"source_path":bad,"data_window":[-2,y,0,y],"path":dst}),
        )
        .unwrap_err();
        assert!(e.contains("invalid deep EXR sample"), "{e}");
        assert_eq!(fs::read(&dst).unwrap(), b"previous master");
    }
    for query in [
        json!({"source_path":src,"depth_range":[2,1],"path":dst}),
        json!({"source_path":src,"depth_range":[-1,2],"path":dst}),
        json!({"source_path":src,"depth_range":[1.,1.000000001],"path":dst}),
        json!({"source_path":src,"depth_range":[0.,1e38_f64*4.],"path":dst}),
        json!({"source_path":src,"data_window":[1,1,0,1],"path":dst}),
        json!({"source_path":src,"data_window":[i32::MIN,0,i32::MAX,1],"path":dst}),
        json!({"source_path":src,"tile_size":[0,1],"path":dst}),
        json!({"source_path":src,"role":"invalid","path":dst}),
        json!({"source_path":src,"resample":true,"path":dst}),
    ] {
        assert!(call("subset_deep_exr", query).is_err());
        assert_eq!(fs::read(&dst).unwrap(), b"previous master");
    }
    assert!(call("subset_deep_exr", json!({"source_path":src,"path":src})).is_err());
    assert_eq!(fs::read(&src).unwrap(), original);
    let query = json!({"source_path":src,"data_window":[-2,3,0,3],"path":dst});
    let mut ss = Session::new();
    ss.resource_limits.max_samples = 4;
    assert!(dispatch(&mut ss, "subset_deep_exr", &query).is_err());
    assert_eq!(fs::read(&dst).unwrap(), b"previous master");
    ss.resource_limits.max_samples = 10;
    ss.resource_limits.memory_bytes = 9 << 20;
    assert!(dispatch(&mut ss, "subset_deep_exr", &query).is_err());
    assert_eq!(fs::read(&dst).unwrap(), b"previous master");
}

// Independently calculated with NumPy linear solve (ASWF standard xy and
// Bradford; no Kimo conversion implementation involved).
const REC709_AP1: [[f64; 3]; 3] = [
    [0.61309740240119, 0.33952314618411, 0.04737945141471],
    [0.07019372246958, 0.91635387905734, 0.01345239847307],
    [0.02061559288223, 0.10956977293814, 0.86981463417964],
];
// Normative ACEScg specification TRA1, published to 10 decimal digits.
const AP0_AP1: [[f64; 3]; 3] = [
    [1.4514393161, -0.2365107469, -0.2149285693],
    [-0.0765537734, 1.1762296998, -0.0996759264],
    [0.0083161484, -0.0060324498, 0.9977163014],
];
const CREATIVE_DEEP: [[f64; 3]; 3] = [[1., 0.125, 0.], [-0.25, 1.5, 0.25], [0., 0.5, 0.75]];
fn test_mv(m: [[f64; 3]; 3], x: [f64; 3]) -> [f64; 3] {
    m.map(|r| r[0] * x[0] + r[1] * x[1] + r[2] * x[2])
}
fn assert_matrix(v: &Value, expected: [[f64; 3]; 3]) {
    for (i, row) in expected.iter().enumerate() {
        for (j, want) in row.iter().enumerate() {
            let got = v[i][j].as_f64().unwrap();
            assert!((got - want).abs() < 1e-9, "{got} vs {want}");
        }
    }
}
fn deep_color(src: &Path, dst: &Path, from: &str, to: &str) -> Result<Value, String> {
    call(
        "convert_deep_color",
        json!({"source_path":src,"path":dst,"from_space":from,"to_space":to}),
    )
}
fn raw_close(got: &[Vec<Vec<f32>>], src: &[Vec<Vec<f32>>], matrix: impl Fn([f64; 3]) -> [f64; 3]) {
    assert_eq!(got.len(), src.len());
    for (ga, sa) in got.iter().zip(src) {
        assert_eq!(ga.len(), sa.len());
        for (g, s) in ga.iter().zip(sa) {
            // alpha, Z and ZBack must remain bit-exact. Per-pixel sequence
            // and duplicate sample multiplicity are also part of the contract.
            for i in [0, 4, 5] {
                assert_eq!(g[i].to_bits(), s[i].to_bits());
            }
            let want = matrix([f64::from(s[3]), f64::from(s[2]), f64::from(s[1])]);
            for (v, w) in [g[3], g[2], g[1]].iter().zip(want) {
                assert!(
                    (f64::from(*v) - w).abs() < 2e-6 + 2e-7 * w.abs(),
                    "{v} vs {w}"
                );
            }
        }
    }
}
fn header_has(bytes: &[u8], key: &str) -> bool {
    let end = attr(bytes, "").0;
    let mut target = key.as_bytes().to_vec();
    target.push(0);
    bytes[..end].windows(target.len()).any(|v| v == target)
}
#[test]
fn deep_gamut_transform_keeps_every_original_sample_and_canonical_metadata() {
    let d = Dir::new();
    let src = fixture("color_deep.exr");
    let originals = d.path("src.exr");
    let dst = d.path("acescg.exr");
    call(
        "subset_deep_exr",
        json!({"source_path":src,"path":originals}),
    )
    .unwrap();
    let source = raw_deep_scan(&originals, 4, 2, 6);
    let r = deep_color(&src, &dst, "lin_rec709_scene", "lin_ap1_scene").unwrap();
    assert_eq!(r["source_samples"], 12);
    assert_eq!(r["output_deep_samples"], 12);
    assert_eq!(r["source_color_declaration_only"], false);
    assert_eq!(
        r["source_metadata_agreement"],
        json!([
            "colorInteropID",
            "chromaticities",
            "ocioColorSpace",
            "oiio:ColorSpace"
        ])
    );
    assert_eq!(
        r["discarded_format_or_config_color_labels"],
        json!(["ocioColorSpace", "oiio:ColorSpace"])
    );
    assert_matrix(&r["gamut_matrix"], REC709_AP1);
    raw_close(&raw_deep_scan(&dst, 4, 2, 6), &source, |v| {
        test_mv(REC709_AP1, v)
    });
    let bytes = fs::read(&dst).unwrap();
    let (at, len) = attr(&bytes, "colorInteropID");
    assert_eq!(&bytes[at..at + len], b"lin_ap1_scene");
    let (at, _) = attr(&bytes, "chromaticities");
    let chroma: [f32; 8] = std::array::from_fn(|i| {
        f32::from_le_bytes(bytes[at + 4 * i..at + 4 * i + 4].try_into().unwrap())
    });
    assert_eq!(
        chroma,
        [0.713, 0.293, 0.165, 0.830, 0.128, 0.044, 0.32168, 0.33767]
    );
    let (at, _) = attr(&bytes, "adoptedNeutral");
    let xy: [f32; 2] = std::array::from_fn(|i| {
        f32::from_le_bytes(bytes[at + 4 * i..at + 4 * i + 4].try_into().unwrap())
    });
    assert_eq!(xy, [0.32168, 0.33767]);
    let (at, _) = attr(&bytes, "whiteLuminance");
    assert_eq!(
        f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()),
        100.
    );
    assert!(header_has(&bytes, "worldToCamera") && header_has(&bytes, "timeCode"));
    assert!(!header_has(&bytes, "ocioColorSpace") && !header_has(&bytes, "oiio:ColorSpace"));
    // Exact identity on the original signed samples, no arithmetic rewrite.
    let r = deep_color(&src, &dst, "lin_rec709_scene", "lin_rec709_scene").unwrap();
    assert_eq!(r["color_transform_applied"], false);
    assert_eq!(raw_deep_scan(&dst, 4, 2, 6), source);
    // A false ST2065-4 compliance claim must not leak into deep output.
    let ap0 = fixture("color_ap0.exr");
    let r = deep_color(&ap0, &dst, "lin_ap0_scene", "lin_ap1_scene").unwrap();
    assert_matrix(&r["gamut_matrix"], AP0_AP1);
    raw_close(&raw_deep_scan(&dst, 4, 2, 6), &source, |v| {
        test_mv(AP0_AP1, v)
    });
    assert!(!header_has(
        &fs::read(&dst).unwrap(),
        "acesImageContainerFlag"
    ));
}
#[test]
fn linear_deep_color_matrix_commutes_with_associated_flat_composite() {
    let d = Dir::new();
    let src = fixture("color_deep.exr");
    let converted = d.path("converted.exr");
    let scan = d.path("scan.exr");
    let before = d.path("before.exr");
    let after = d.path("after.exr");
    let again = d.path("again.exr");
    let args = json!({"source_path":src,"path":converted,"from_space":"lin_rec709_scene","to_space":"lin_ap1_scene","exposure_stops":1,"matrix":CREATIVE_DEEP,"tile_size":[3,2]});
    call("convert_deep_color", args.clone()).unwrap();
    let mut q = args;
    q["path"] = json!(scan);
    q.as_object_mut().unwrap().remove("tile_size");
    call("convert_deep_color", q).unwrap();
    flat(&src, &before).unwrap();
    flat(&converted, &after).unwrap();
    flat(&scan, &again).unwrap();
    assert_eq!(fs::read(&after).unwrap(), fs::read(&again).unwrap());
    let original = pixels(&before);
    let transformed = pixels(&after);
    for (a, b) in original.iter().zip(transformed) {
        let c = test_mv(
            CREATIVE_DEEP,
            test_mv(REC709_AP1, [a[0] as f64, a[1] as f64, a[2] as f64]),
        )
        .map(|v| 2. * v);
        for j in 0..3 {
            assert!((c[j] - f64::from(b[j])).abs() < 3e-6);
        }
        assert_eq!(a[3].to_bits(), b[3].to_bits());
    }
    // Alpha-zero volumetric emission is not erased by unpremultiplication.
    assert_eq!(original[2][3], 0.);
    let transformed = pixels(&again);
    assert_eq!(transformed[2][3], 0.);
    assert!(transformed[2][0].abs() > 1.);
}
#[test]
fn all_scene_linear_gamut_roundtrips_and_explicit_routes() {
    let d = Dir::new();
    let src = fixture("color_deep.exr");
    let original = d.path("original.exr");
    call(
        "subset_deep_exr",
        json!({"source_path":src,"path":original}),
    )
    .unwrap();
    let raw = raw_deep_scan(&original, 4, 2, 6);
    let a = d.path("a.exr");
    let b = d.path("b.exr");
    for space in [
        "lin_rec2020_scene",
        "lin_p3d65_scene",
        "lin_ap1_scene",
        "lin_ap0_scene",
    ] {
        deep_color(&src, &a, "lin_rec709_scene", space).unwrap();
        deep_color(&a, &b, space, "lin_rec709_scene").unwrap();
        raw_close(&raw_deep_scan(&b, 4, 2, 6), &raw, |v| v);
    }
    let r = deep_color(
        &fixture("points.exr"),
        &a,
        "lin_rec709_scene",
        "lin_rec2020_scene",
    )
    .unwrap();
    assert_eq!(r["source_color_declaration_only"], true);
    let layered = fixture("layered_deep_tiles.exr");
    let q = json!({"source_path":layered,"source_part_index":1,"source_channels":routed("beauty"),"path":a,"from_space":"lin_rec709_scene","to_space":"lin_ap1_scene"});
    let r = call("convert_deep_color", q).unwrap();
    assert_eq!(r["source_ignored_channels"], 30);
    assert_eq!(r["output_deep_samples"], 5);
}
#[test]
fn deep_color_conflicting_or_invalid_metadata_and_rgb_overflow_fail_closed() {
    let d = Dir::new();
    let src = fixture("color_deep.exr");
    let dst = d.path("master.exr");
    let bad = d.path("bad.exr");
    fs::write(&dst, b"previous master").unwrap();
    let original = fs::read(&src).unwrap();
    assert!(deep_color(&src, &dst, "lin_rec2020_scene", "lin_ap1_scene")
        .unwrap_err()
        .contains("colorInteropID"));
    for (key, value, msg) in [
        (
            "chromaticities",
            0.65f32.to_le_bytes().to_vec(),
            "chromaticities",
        ),
        ("ocioColorSpace", vec![b'X'], "OCIO"),
        ("oiio:ColorSpace", vec![b'X'], "OIIO"),
        (
            "whiteLuminance",
            0f32.to_le_bytes().to_vec(),
            "whiteLuminance",
        ),
        (
            "adoptedNeutral",
            0.3f32.to_le_bytes().to_vec(),
            "adoptedNeutral",
        ),
    ] {
        let mut raw = original.clone();
        let at = attr(&raw, key).0;
        raw[at..at + value.len()].copy_from_slice(&value);
        fs::write(&bad, &raw).unwrap();
        let e = deep_color(&bad, &dst, "lin_rec709_scene", "lin_ap1_scene").unwrap_err();
        assert!(e.contains(msg), "{e}");
        assert_eq!(fs::read(&dst).unwrap(), b"previous master");
        if key == "adoptedNeutral" {
            // Same nominal white point: preserve the custom neutral.
            let oth = d.path("same_white.exr");
            deep_color(&bad, &oth, "lin_rec709_scene", "lin_rec2020_scene").unwrap();
            let raw = fs::read(&oth).unwrap();
            let at = attr(&raw, key).0;
            assert_eq!(f32::from_le_bytes(raw[at..at + 4].try_into().unwrap()), 0.3);
        }
    }
    // Input RGB can be finite float32 yet exposure makes the output overflow.
    // The original NONE-compressed first beauty scanline contains 2 samples
    // and channels A,B,G(HALF),R,Z,ZBack in file order.
    let mut raw = fs::read(fixture("beauty.exr")).unwrap();
    let table = attr(&raw, "").0;
    let off = u64::from_le_bytes(raw[table..table + 8].try_into().unwrap()) as usize;
    raw[off + 60..off + 64].copy_from_slice(&f32::MAX.to_le_bytes());
    fs::write(&bad, &raw).unwrap();
    let e=call("convert_deep_color",json!({"source_path":bad,"path":dst,"from_space":"lin_rec709_scene","to_space":"lin_rec709_scene","exposure_stops":1})).unwrap_err();
    assert!(e.contains("range"), "{e}");
    assert_eq!(fs::read(&dst).unwrap(), b"previous master");
    let base = json!({"source_path":src,"path":dst,"from_space":"lin_rec709_scene","to_space":"lin_ap1_scene"});
    for (key, val) in [
        ("from_space", json!("srgb_rec709_scene")),
        ("to_space", json!("lin_ciexyzd65_scene")),
        ("matrix", json!([[17, 0, 0], [0, 1, 0], [0, 0, 1]])),
        ("matrix", json!([[1, 0], [0, 1]])),
        ("exposure_stops", json!(21)),
        ("gamma", json!(2.2)),
        ("path", json!(src)),
        ("tile_size", json!([0, 1])),
    ] {
        let mut q = base.clone();
        q[key] = val;
        assert!(call("convert_deep_color", q).is_err(), "{key}");
        assert_eq!(fs::read(&dst).unwrap(), b"previous master");
    }
    assert_eq!(fs::read(&src).unwrap(), original);
    let mut ss = Session::new();
    ss.resource_limits.memory_bytes = 9 << 20;
    assert!(dispatch(&mut ss, "convert_deep_color", &base).is_err());
    assert_eq!(fs::read(&dst).unwrap(), b"previous master");
}

#[test]
fn independently_color_managed_original_plates_merge_without_flattening() {
    let d = Dir::new();
    let a = d.path("rec709_to_ap1.exr");
    let b = d.path("ap0_to_ap1.exr");
    deep_color(
        &fixture("color_deep.exr"),
        &a,
        "lin_rec709_scene",
        "lin_ap1_scene",
    )
    .unwrap();
    deep_color(
        &fixture("color_ap0.exr"),
        &b,
        "lin_ap0_scene",
        "lin_ap1_scene",
    )
    .unwrap();
    let merged = d.path("merged.exr");
    let flat_path = d.path("flattened.exr");
    let r = call(
        "merge_deep_stack",
        json!({"plates":[{"source_path":a},{"source_path":b}],"path":merged,"tile_size":[3,2]}),
    )
    .unwrap();
    assert_eq!(r["input_samples"], 24);
    flat(&merged, &flat_path).unwrap();
    let actual = pixels(&flat_path);
    // Two equal-density coincident volumes, A=.75 each. Combined alpha is
    // .9375 and the original associated RGBs contribute with factor .625.
    let rgb_a = test_mv(REC709_AP1, [3., -1.5, 2.]);
    let rgb_b = test_mv(AP0_AP1, [3., -1.5, 2.]);
    let want: [f32; 4] = std::array::from_fn(|i| {
        if i == 3 {
            0.9375
        } else {
            (0.625 * (rgb_a[i] + rgb_b[i])) as f32
        }
    });
    approx(&[actual[0]], &[want]);
    // Two coincident alpha-zero radiance volumes add, never disappear.
    let rgb_a = test_mv(REC709_AP1, [8., -4., 2.]);
    let rgb_b = test_mv(AP0_AP1, [8., -4., 2.]);
    let want: [f32; 4] = std::array::from_fn(|i| {
        if i == 3 {
            0.
        } else {
            (rgb_a[i] + rgb_b[i]) as f32
        }
    });
    // Both independent source transforms round to float32 once before merge.
    for i in 0..4 {
        assert!((actual[2][i] - want[i]).abs() < 4e-6);
    }
}

// Independent native-byte reader of the output NONE scanlines. Does not
// call Kimo or coerce UINT/HALF/FLOAT to a common floating representation.
#[derive(Debug, PartialEq, Eq)]
struct NativeChannel {
    name: String,
    kind: u32,
    p_linear: u8,
    size: usize,
}
fn native_scan(path: &Path, w: usize, h: usize) -> (Vec<NativeChannel>, Vec<Vec<Vec<u32>>>) {
    let raw = fs::read(path).unwrap();
    let (at, len) = attr(&raw, "type");
    assert_eq!(&raw[at..at + len], b"deepscanline");
    assert_eq!(raw[attr(&raw, "compression").0], 0);
    let u32at = |i: usize| u32::from_le_bytes(raw[i..i + 4].try_into().unwrap());
    let u64at = |i: usize| u64::from_le_bytes(raw[i..i + 8].try_into().unwrap()) as usize;
    let mut channels = Vec::new();
    let (mut i, len) = attr(&raw, "channels");
    let end = i + len;
    while raw[i] != 0 {
        let n = raw[i..].iter().position(|v| *v == 0).unwrap();
        let name = std::str::from_utf8(&raw[i..i + n]).unwrap().to_owned();
        i += n + 1;
        let kind = u32at(i);
        let p_linear = raw[i + 4];
        assert_eq!(u32at(i + 8), 1);
        assert_eq!(u32at(i + 12), 1);
        i += 16;
        channels.push(NativeChannel {
            name,
            kind,
            p_linear,
            size: if kind == 1 { 2 } else { 4 },
        });
    }
    assert_eq!(i + 1, end);
    let stride: usize = channels.iter().map(|c| c.size).sum();
    let table = attr(&raw, "").0;
    let mut pixels = Vec::new();
    for y in 0..h {
        let off = u64at(table + y * 8);
        assert_eq!(u64at(off + 4), w * 4);
        let total = u32at(off + 28 + (w - 1) * 4) as usize;
        assert_eq!(u64at(off + 12), total * stride);
        assert_eq!(u64at(off + 20), total * stride);
        let source = off + 28 + w * 4;
        let mut start = 0;
        for x in 0..w {
            let end = u32at(off + 28 + x * 4) as usize;
            let samples = (start..end)
                .map(|j| {
                    let mut base = source;
                    channels
                        .iter()
                        .map(|c| {
                            let pos = base + j * c.size;
                            let val = if c.size == 2 {
                                u16::from_le_bytes(raw[pos..pos + 2].try_into().unwrap()) as u32
                            } else {
                                u32at(pos)
                            };
                            base += total * c.size;
                            val
                        })
                        .collect()
                })
                .collect();
            pixels.push(samples);
            start = end;
        }
    }
    (channels, pixels)
}
const RAW_LONG: &str = "utility.long.name.for.exact.deep.sample.extraction";
const RAW_META: &str = "studio.sample.dictionary.long.attribute";
const RAW_COUNTS: [[usize; 5]; 3] = [[3, 0, 2, 1, 4], [0, 2, 0, 3, 1], [1, 0, 2, 0, 1]];
fn raw_reference(n: &str, x: usize, y: usize, j: usize) -> u32 {
    let (i, pattern): (usize, &[u32]) = match n {
        "object.ID" => (0, &[0xffffffff, 0xdeadbeef, 0x01000001, 0]),
        "motion.velocity.X" => (
            1,
            &[0x7fc01234, 0x80000000, 0x7f800000, 0xff800000, 0x3f800000],
        ),
        "normal.Sample.Half" => (2, &[0x7e11, 0x8000, 0x7c00, 0xfc00, 0x3c00, 0x0001]),
        RAW_LONG => (
            3,
            &[0x7fa12345, 0xffc01234, 0x00000001, 0x80000000, 0x40000000],
        ),
        "P.X" => (4, &[0x40800000, 0x3f800000, 0xc0000000]),
        _ => panic!("unexpected channel {n}"),
    };
    pattern[(y * 5 + x + j + i) % pattern.len()]
}
fn assert_native(path: &Path, origin: [i32; 2], w: usize, h: usize, names: &[&str]) {
    let (channels, actual) = native_scan(path, w, h);
    let mut expected_names = names.to_vec();
    expected_names.sort();
    assert_eq!(
        channels.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        expected_names
    );
    for c in &channels {
        assert_eq!(
            c.kind,
            match c.name.as_str() {
                "object.ID" => 0,
                "normal.Sample.Half" => 1,
                _ => 2,
            }
        );
        assert_eq!(
            c.p_linear,
            u8::from(c.name == "object.ID" || c.name == RAW_LONG)
        );
    }
    for y in 0..h {
        for x in 0..w {
            let sx = origin[0] + x as i32 + 2;
            let sy = origin[1] + y as i32 - 3;
            let want: Vec<Vec<u32>> = if (0..5).contains(&sx) && (0..3).contains(&sy) {
                (0..RAW_COUNTS[sy as usize][sx as usize])
                    .map(|j| {
                        channels
                            .iter()
                            .map(|c| raw_reference(&c.name, sx as usize, sy as usize, j))
                            .collect()
                    })
                    .collect()
            } else {
                vec![]
            };
            assert_eq!(actual[y * w + x], want, "raw sample bits at {x},{y}");
        }
    }
}
#[test]
fn native_deep_types_bits_and_file_order_are_lossless_under_all_codecs() {
    let d = Dir::new();
    let src = fixture("raw_channels.exr");
    let out = d.path("output.exr");
    let names = [
        "P.X",
        "object.ID",
        "normal.Sample.Half",
        "motion.velocity.X",
        RAW_LONG,
    ];
    let mut expected = None;
    for part in 0..3 {
        let r=call("extract_deep_channels",json!({"source_path":src,"source_part_index":part,"path":out,"metadata_keys":[RAW_META,"studio.sampleScale"]})).unwrap();
        assert_eq!(r["source_samples"], 20);
        assert_eq!(r["output_deep_samples"], 20);
        assert_eq!(r["source_channel_count"], 5);
        assert_eq!(r["omitted_channel_count"], 0);
        assert_eq!(r["optical_values_validated"], false);
        assert_eq!(r["native_sample_bits_preserved"], true);
        assert_native(&out, [-2, 3], 5, 3, &names);
        let bytes = fs::read(&out).unwrap();
        assert_ne!(
            u32::from_le_bytes(bytes[4..8].try_into().unwrap()) & 0x400,
            0
        );
        let (at, n) = attr(&bytes, "colorInteropID");
        assert_eq!(&bytes[at..at + n], b"data");
        let (at, n) = attr(&bytes, RAW_META);
        assert_eq!(
            &bytes[at..at + n],
            b"native object hash and utility sample dictionary"
        );
        let (at, n) = attr(&bytes, "studio.sampleScale");
        assert_eq!(n, 4);
        assert_eq!(
            f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()),
            2.5
        );
        assert_eq!(attr(&bytes, "timeCode").1, 8);
        assert_eq!(attr(&bytes, "worldToCamera").1, 64);
        if let Some(want) = &expected {
            assert_eq!(&bytes, want);
        } else {
            expected = Some(bytes);
        }
    }
    // A raw utility-only EXR is intentionally not a valid RGBAZ optical plate.
    assert!(flat(&out, &d.path("invalid_flat.exr")).is_err());
}
#[test]
fn arbitrary_named_crop_pad_and_tiled_output_retain_native_channel_bytes() {
    let d = Dir::new();
    let src = fixture("raw_channels.exr");
    let crop = d.path("crop.exr");
    let tile = d.path("tile.exr");
    let scan = d.path("scan.exr");
    let names = [
        RAW_LONG,
        "object.ID",
        "normal.Sample.Half",
        "motion.velocity.X",
    ];
    let q = json!({"source_path":src,"source_part_index":0,"channels":names,"data_window":[-3,4,1,6],"metadata_keys":[RAW_META,"studio.sampleScale"],"path":crop});
    let r = call("extract_deep_channels", q.clone()).unwrap();
    assert_eq!(r["source_samples"], 20);
    assert_eq!(r["output_deep_samples"], 8);
    assert_eq!(r["omitted_channel_count"], 1);
    assert_eq!(r["preserved_original_color_metadata"], false);
    assert_eq!(r["data_window"], json!([-3, 4, 1, 6]));
    assert_eq!(r["display_window"], json!([-4, 0, 10, 8]));
    assert_native(&crop, [-3, 4], 5, 3, &names);
    assert!(!header_has(&fs::read(&crop).unwrap(), "colorInteropID"));
    let mut q = q;
    q["source_part_index"] = json!(2);
    q["path"] = json!(tile);
    q["tile_size"] = json!([3, 2]);
    q["preserve_color_metadata"] = json!(true);
    call("extract_deep_channels", q).unwrap();
    let bytes = fs::read(&tile).unwrap();
    let (at, n) = attr(&bytes, "type");
    assert_eq!(&bytes[at..at + n], b"deeptile");
    assert!(header_has(&bytes, "colorInteropID"));
    call("extract_deep_channels",json!({"source_path":tile,"path":scan,"preserve_color_metadata":false,"metadata_keys":[RAW_META,"studio.sampleScale"]})).unwrap();
    assert_eq!(fs::read(&crop).unwrap(), fs::read(&scan).unwrap());
    // Empty wholly disjoint data window is still a deep native channel file.
    let r=call("extract_deep_channels",json!({"source_path":src,"source_part_index":1,"channels":["object.ID"],"data_window":[100,100,100,100],"path":scan})).unwrap();
    assert_eq!(r["source_samples"], 20);
    assert_eq!(r["output_deep_samples"], 0);
    assert_native(&scan, [100, 100], 1, 1, &["object.ID"]);
    // Utility channels inside a 36-channel beauty part are also legal without
    // selecting any RGB or depth, and native UINT is never converted to FLOAT.
    let r=call("extract_deep_channels",json!({"source_path":fixture("layered_deep_tiles.exr"),"source_part_index":1,"channels":["object.ID","utility.nan"],"path":scan})).unwrap();
    assert_eq!(r["source_samples"], 5);
    assert_eq!(r["output_deep_samples"], 5);
    let (channels, pixels) = native_scan(&scan, 3, 2);
    assert_eq!(channels[0].kind, 0);
    assert_eq!(channels[1].kind, 2);
    for pixel in pixels {
        for sample in pixel {
            assert_eq!(sample[0], 0xffffffff);
            assert!(f32::from_bits(sample[1]).is_nan());
        }
    }
}
#[test]
fn raw_deep_cannot_hide_corrupt_count_tables_but_preserves_nonfinite_payloads() {
    let d = Dir::new();
    let bad = d.path("bad.exr");
    let dst = d.path("master.exr");
    let src = fixture("raw_channels.exr");
    fs::write(&dst, b"prior master").unwrap();
    let original = fs::read(&src).unwrap();
    for q in [
        json!({"source_path":src,"path":dst}),
        json!({"source_path":src,"source_part_index":3,"path":dst}),
        json!({"source_path":src,"source_part_index":0,"channels":[],"path":dst}),
        json!({"source_path":src,"source_part_index":0,"channels":["object.ID","object.ID"],"path":dst}),
        json!({"source_path":src,"source_part_index":0,"channels":["Object.ID"],"path":dst}),
        json!({"source_path":src,"source_part_index":0,"metadata_keys":["missing"],"path":dst}),
        json!({"source_path":src,"source_part_index":0,"metadata_keys":["channels"],"path":dst}),
        json!({"source_path":src,"source_part_index":0,"metadata_keys":["colorInteropID"],"path":dst}),
        json!({"source_path":src,"source_part_index":0,"metadata_keys":[RAW_META,RAW_META],"path":dst}),
        json!({"source_path":src,"source_part_index":0,"data_window":[0,0,-1,-1],"path":dst}),
        json!({"source_path":src,"source_part_index":0,"tile_size":[0,1],"path":dst}),
    ] {
        assert!(call("extract_deep_channels", q).is_err());
        assert_eq!(fs::read(&dst).unwrap(), b"prior master");
    }
    assert!(call(
        "extract_deep_channels",
        json!({"source_path":src,"source_part_index":0,"path":src})
    )
    .is_err());
    assert_eq!(fs::read(&src).unwrap(), original);
    // Redirect a selected chunk to an unrelated multipart header. All chunk
    // locations including unselected siblings are structurally validated.
    let (counts, t) = multipart_tables(&original);
    let mut raw = original.clone();
    let other = raw[t + counts[0] * 8..t + counts[0] * 8 + 8].to_vec();
    raw[t..t + 8].copy_from_slice(&other);
    fs::write(&bad, &raw).unwrap();
    assert!(call(
        "extract_deep_channels",
        json!({"source_path":bad,"source_part_index":0,"path":dst})
    )
    .is_err());
    assert_eq!(fs::read(&dst).unwrap(), b"prior master");
    // A structurally bad cumulative count outside the requested spatial crop
    // must be detected; the extraction does not defer validation by cropping.
    let mut bytes = fs::read(fixture("beauty.exr")).unwrap();
    let table = attr(&bytes, "").0;
    let off = u64::from_le_bytes(bytes[table..table + 8].try_into().unwrap()) as usize;
    bytes[off + 28..off + 32].copy_from_slice(&4097u32.to_le_bytes());
    fs::write(&bad, &bytes).unwrap();
    assert!(call(
        "extract_deep_channels",
        json!({"source_path":bad,"channels":["A"],"data_window":[-2,4,0,4],"path":dst})
    )
    .is_err());
    assert_eq!(fs::read(&dst).unwrap(), b"prior master");
    // An arbitrary NaN bit pattern in the original A channel is NOT a
    // structural defect in raw extraction (but is invalid optical opacity).
    let mut bytes = fs::read(fixture("beauty.exr")).unwrap();
    bytes[off + 40..off + 44].copy_from_slice(&0x7fc01234u32.to_le_bytes());
    fs::write(&bad, &bytes).unwrap();
    let out = d.path("raw.exr");
    call(
        "extract_deep_channels",
        json!({"source_path":bad,"path":out}),
    )
    .unwrap();
    let (c, p) = native_scan(&out, 3, 2);
    assert_eq!(c[0].name, "A");
    assert_eq!(p[0][0][0], 0x7fc01234);
    assert!(flat(&out, &d.path("not_optical.exr")).is_err());
    let mut ss = Session::new();
    ss.resource_limits.memory_bytes = 9 << 20;
    let q = json!({"source_path":src,"source_part_index":0,"path":dst});
    assert!(dispatch(&mut ss, "extract_deep_channels", &q).is_err());
    assert_eq!(fs::read(&dst).unwrap(), b"prior master");
}

const JOIN_ANCHORS: [&str; 3] = ["sample.ID", "Z", "ZBack"];
const JOIN_NAMES: [&str; 11] = [
    "sample.ID",
    "Z",
    "ZBack",
    "A",
    "B",
    "G",
    "R",
    "object.ID",
    "motion.X",
    "normal.X",
    "utility.hash",
];
fn join_bits(name: &str, x: usize, y: usize, j: usize) -> u32 {
    match name {
        "sample.ID" => 0xf1000000 + ((y * 5 + x) * 16 + j) as u32,
        "object.ID" => 0xdeadbeef,
        "Z" | "ZBack" => [4f32, 4., 2., 8.][j].to_bits(),
        "R" => [2f32, -3., 0.25, 6.][j].to_bits(),
        "G" => [0xc000, 0x3c00, 0x4400, 0x3800][j],
        "B" => [4f32, 3., -2., 0.5][j].to_bits(),
        "A" => [0.5f32, 1., 0., 0.25][j].to_bits(),
        "motion.X" => [0x7fc01234, 0x80000000, 0x7f800000, 0x00000001][j],
        "normal.X" => [0x7e11, 0x8000, 0x3c00, 0x0001][j],
        "utility.hash" => [0xffffffff, 0x01000001, 0xdeadbeef, 0x8ff10000][j],
        _ => panic!("unexpected joined channel {name}"),
    }
}
fn assert_joined_native(path: &Path, names: &[&str]) {
    let (channels, pixels) = native_scan(path, 5, 3);
    let mut n = names.to_vec();
    n.sort();
    assert_eq!(
        channels.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        n
    );
    for c in &channels {
        assert_eq!(
            c.kind,
            match c.name.as_str() {
                "sample.ID" | "object.ID" | "utility.hash" => 0,
                "G" | "normal.X" => 1,
                _ => 2,
            }
        );
        assert_eq!(
            c.p_linear,
            u8::from(matches!(
                c.name.as_str(),
                "sample.ID" | "object.ID" | "utility.hash"
            ))
        );
    }
    for (y, row) in RAW_COUNTS.iter().enumerate() {
        for (x, count) in row.iter().enumerate() {
            let want: Vec<Vec<u32>> = (0..*count)
                .map(|j| {
                    channels
                        .iter()
                        .map(|c| join_bits(&c.name, x, y, j))
                        .collect()
                })
                .collect();
            assert_eq!(pixels[y * 5 + x], want, "joined bits at {x},{y}");
        }
    }
}
fn join_part(src: &Path, part: usize) -> Value {
    json!({"source_path":src,"part_index":part})
}
#[test]
fn deep_channel_join_exactly_reorders_genuine_native_samples_by_unique_keys() {
    let d = Dir::new();
    let src = fixture("join_plates.exr");
    let out = d.path("joined.exr");
    let tile = d.path("tile.exr");
    let scan = d.path("scan.exr");
    let inputs = [join_part(&src, 0), join_part(&src, 1), join_part(&src, 2)];
    let q = json!({"inputs":inputs,"anchors":JOIN_ANCHORS,"metadata_keys":["studio.sampleDictionary"],"path":out,"allow_reorder":true});
    let r = call("join_deep_channels", q.clone()).unwrap();
    assert_eq!(r["input_samples"], 60);
    assert_eq!(r["output_deep_samples"], 20);
    assert_eq!(r["reordered_pixels"], 6);
    assert_eq!(r["reordered_input_pixels"], 12);
    assert_eq!(r["moved_samples"], 30);
    assert_eq!(r["native_sample_bits_preserved"], true);
    assert_eq!(r["optical_values_validated"], false);
    assert_joined_native(&out, &JOIN_NAMES);
    let bytes = fs::read(&out).unwrap();
    let (at, n) = attr(&bytes, "studio.sampleDictionary");
    assert_eq!(&bytes[at..at + n], b"common-v1");
    let (at, n) = attr(&bytes, "colorInteropID");
    assert_eq!(&bytes[at..at + n], b"lin_rec709_scene");
    let mut q = q;
    q["path"] = json!(tile);
    q["tile_size"] = json!([3, 2]);
    call("join_deep_channels", q).unwrap();
    call(
        "extract_deep_channels",
        json!({"source_path":tile,"path":scan,"metadata_keys":["studio.sampleDictionary"]}),
    )
    .unwrap();
    assert_eq!(fs::read(&scan).unwrap(), bytes);
    // No reorder permission = never guess the correspondence from counts.
    let error = call(
        "join_deep_channels",
        json!({"inputs":inputs,"anchors":JOIN_ANCHORS,"path":out}),
    )
    .unwrap_err();
    assert!(error.contains("order/key differs"), "{error}");
    assert_eq!(fs::read(out).unwrap(), bytes);
}
#[test]
fn deep_native_split_rejoin_roundtrip_uses_primary_order_without_reordering() {
    let d = Dir::new();
    let src = fixture("join_plates.exr");
    let a = d.path("beauty.exr");
    let b = d.path("ids.exr");
    let out = d.path("joined.exr");
    let original = d.path("original.exr");
    call("extract_deep_channels",json!({"source_path":src,"source_part_index":0,"channels":["sample.ID","Z","ZBack","R","G","B","A"],"path":a,"preserve_color_metadata":true,"metadata_keys":["studio.sampleDictionary"],"tile_size":[3,2]})).unwrap();
    call("extract_deep_channels",json!({"source_path":src,"source_part_index":0,"channels":["sample.ID","Z","ZBack","object.ID"],"path":b,"preserve_color_metadata":true,"metadata_keys":["studio.sampleDictionary"]})).unwrap();
    let r=call("join_deep_channels",json!({"inputs":[{"source_path":a},{"source_path":b}],"anchors":JOIN_ANCHORS,"metadata_keys":["studio.sampleDictionary"],"path":out})).unwrap();
    assert_eq!(r["reordered_pixels"], 0);
    assert_eq!(r["output_deep_samples"], 20);
    let names = ["sample.ID", "Z", "ZBack", "A", "B", "G", "R", "object.ID"];
    assert_joined_native(&out, &names);
    call("extract_deep_channels",json!({"source_path":src,"source_part_index":0,"path":original,"metadata_keys":["studio.sampleDictionary"]})).unwrap();
    assert_eq!(fs::read(original).unwrap(), fs::read(&out).unwrap());
    // Same Z/ZBack is not identity: these exact same split passes without
    // sample.ID retain duplicate depths and are intentionally ambiguous.
    call(
        "extract_deep_channels",
        json!({"source_path":src,"source_part_index":0,"channels":["Z","ZBack","R"],"path":a}),
    )
    .unwrap();
    call("extract_deep_channels",json!({"source_path":src,"source_part_index":0,"channels":["Z","ZBack","object.ID"],"path":b})).unwrap();
    let before = fs::read(&out).unwrap();
    let error=call("join_deep_channels",json!({"inputs":[{"source_path":a},{"source_path":b}],"anchors":["Z","ZBack"],"allow_reorder":true,"path":out})).unwrap_err();
    assert!(error.contains("ambiguous duplicate primary"), "{error}");
    assert_eq!(fs::read(&out).unwrap(), before);
}
#[test]
fn deep_join_missing_duplicate_wrong_depth_and_native_types_fail_closed() {
    let d = Dir::new();
    let src = fixture("join_plates.exr");
    let dst = d.path("master.exr");
    fs::write(&dst, b"previous master").unwrap();
    for (part, want) in [
        (3, "ambiguous duplicate secondary"),
        (4, "missing matching deep sample anchor"),
        (5, "missing matching deep sample anchor"),
        (6, "pixel sample counts differ"),
        (7, "registered data/display window or metadata differs"),
        (8, "requested custom metadata differs"),
        (9, "anchor native type or pLinear differs"),
        (10, "anchor native type or pLinear differs"),
    ] {
        let e=call("join_deep_channels",json!({"inputs":[join_part(&src,0),join_part(&src,part)],"anchors":JOIN_ANCHORS,"allow_reorder":true,"metadata_keys":["studio.sampleDictionary"],"path":dst})).unwrap_err();
        assert!(e.contains(want), "part {part}: {e}");
        assert_eq!(fs::read(&dst).unwrap(), b"previous master");
    }
    for (inputs, anchors) in [
        (vec![join_part(&src, 0)], json!(JOIN_ANCHORS)),
        (vec![join_part(&src, 0); 9], json!(JOIN_ANCHORS)),
        (
            vec![join_part(&src, 0), join_part(&src, 0)],
            json!(JOIN_ANCHORS),
        ),
        (
            vec![join_part(&src, 0), join_part(&src, 1)],
            json!(["sample.ID", "sample.ID"]),
        ),
        (
            vec![join_part(&src, 0), join_part(&src, 1)],
            json!(["missing"]),
        ),
        (
            vec![join_part(&src, 0), join_part(&src, 1)],
            json!(["sample.ID", "Z"]),
        ), // duplicated non-anchor ZBack
    ] {
        assert!(call(
            "join_deep_channels",
            json!({"inputs":inputs,"anchors":anchors,"allow_reorder":true,"path":dst})
        )
        .is_err());
        assert_eq!(fs::read(&dst).unwrap(), b"previous master");
    }
    // Each original plate is only 20 samples. The aggregate 40 must still
    // respect the caller's sample and memory limits.
    let inputs = [join_part(&src, 0), join_part(&src, 1)];
    let q = json!({"inputs":inputs,"anchors":JOIN_ANCHORS,"allow_reorder":true,"path":dst});
    let mut ss = Session::new();
    ss.resource_limits.max_samples = 20;
    let error = dispatch(&mut ss, "join_deep_channels", &q).unwrap_err();
    assert!(error.contains("aggregate"), "{error}");
    assert_eq!(fs::read(&dst).unwrap(), b"previous master");
    ss.resource_limits.max_samples = 100;
    ss.resource_limits.memory_bytes = 16 << 20;
    let error = dispatch(&mut ss, "join_deep_channels", &q).unwrap_err();
    assert!(error.contains("memory"), "{error}");
    assert_eq!(fs::read(&dst).unwrap(), b"previous master");
    let before = fs::read(&src).unwrap();
    assert!(call(
        "join_deep_channels",
        json!({"inputs":inputs,"anchors":JOIN_ANCHORS,"path":src})
    )
    .is_err());
    assert_eq!(fs::read(src).unwrap(), before);
}

fn density_passes() -> Value {
    json!([{"r":"R","g":"G","b":"B"},{"r":"lighting.R","g":"lighting.G","b":"lighting.B"}])
}
fn density_value(
    ch: &[NativeChannel],
    samples: &[Vec<Vec<u32>>],
    pixel: usize,
    j: usize,
    name: &str,
) -> f32 {
    let i = ch.iter().position(|c| c.name == name).unwrap();
    let v = samples[pixel][j][i];
    if ch[i].kind == 1 {
        exr::prelude::f16::from_bits(v as u16).to_f32()
    } else {
        assert_eq!(ch[i].kind, 2);
        f32::from_bits(v)
    }
}
fn assert_native_unedited(
    before: &(Vec<NativeChannel>, Vec<Vec<Vec<u32>>>),
    after: &(Vec<NativeChannel>, Vec<Vec<Vec<u32>>>),
    edited: &[&str],
) {
    assert_eq!(before.0.len(), after.0.len());
    assert_eq!(before.1.len(), after.1.len());
    for (i, (a, b)) in before.0.iter().zip(&after.0).enumerate() {
        assert_eq!(a.name, b.name);
        assert_eq!(a.p_linear, b.p_linear);
        if edited.contains(&a.name.as_str()) {
            assert_eq!(b.kind, 2);
        } else {
            assert_eq!(a, b);
        }
        for (src, dst) in before.1.iter().zip(&after.1) {
            assert_eq!(src.len(), dst.len());
            if !edited.contains(&a.name.as_str()) {
                for (s, d) in src.iter().zip(dst) {
                    assert_eq!(s[i], d[i], "native AOV {} changed", a.name);
                }
            }
        }
    }
}
#[test]
fn physical_deep_density_edit_preserves_all_native_aovs_and_associated_passes() {
    let d = Dir::new();
    let src = fixture("density.exr");
    let original = d.path("original.exr");
    let edited = d.path("volume.exr");
    call("extract_deep_channels",json!({"source_path":src,"source_part_index":0,"path":original,"metadata_keys":["studio.sampleDictionary"]})).unwrap();
    let before = native_scan(&original, 4, 2);
    let r=call("remap_deep_density",json!({"source_path":src,"source_part_index":0,"path":edited,"opacity_channel":"A","color_passes":density_passes(),"density_scale":0.5,"metadata_keys":["studio.sampleDictionary"]})).unwrap();
    assert_eq!(r["source_samples"], 12);
    assert_eq!(r["output_deep_samples"], 12);
    assert_eq!(r["volume_samples"], 5);
    assert_eq!(r["point_samples"], 7);
    assert_eq!(r["density_remapped_samples"], 5);
    assert_eq!(r["promoted_half_channels"], json!(["G", "lighting.G"]));
    let after = native_scan(&edited, 4, 2);
    let semantic = ["A", "R", "G", "B", "lighting.R", "lighting.G", "lighting.B"];
    assert_native_unedited(&before, &after, &semantic);
    let get = |px, j, name| density_value(&after.0, &after.1, px, j, name);
    // Alpha .75 volume is half as dense: T=sqrt(.25)=.5, opacity .5,
    // constant source radiance gives associated RGB scaling 2/3.
    assert_eq!(get(0, 0, "A"), 0.5);
    assert_eq!(get(0, 0, "R"), 2.);
    assert_eq!(get(0, 0, "G"), -1.);
    assert!((get(0, 0, "B") - 4. / 3.).abs() < 1e-6);
    assert_eq!(get(0, 0, "lighting.R"), 4.);
    assert_eq!(get(0, 0, "lighting.G"), -2.);
    // Zero-opacity volumetric emission scales by d, not zero or infinity.
    assert_eq!(get(2, 0, "A"), 0.);
    assert_eq!(get(2, 0, "R"), 4.);
    assert_eq!(get(2, 0, "G"), -2.);
    assert_eq!(get(2, 0, "lighting.R"), 8.);
    // Exactly opaque original volume remains opaque for any positive d.
    assert_eq!(get(3, 0, "A"), 1.);
    assert_eq!(get(3, 0, "R"), 3.);
    assert!((get(5, 0, "A") - 5e-21).abs() < 1e-27);
    assert_eq!(get(5, 0, "R"), -1.5);
    assert_eq!(get(5, 0, "lighting.R"), -3.);
    for px in [1, 4] {
        for j in 0..before.1[px].len() {
            for name in semantic {
                assert_eq!(
                    get(px, j, name).to_bits(),
                    density_value(&before.0, &before.1, px, j, name).to_bits()
                );
            }
        }
    }
    // Actual optical flatten operations can consume explicitly selected
    // edited passes, while preserving unselected native utility channels.
    let flat = d.path("flat.exr");
    for (route, want) in [
        (
            json!({"r":"R","g":"G","b":"B","a":"A"}),
            [2., -1., 4. / 3., 0.5],
        ),
        (
            json!({"r":"lighting.R","g":"lighting.G","b":"lighting.B","a":"A"}),
            [4., -2., 8. / 3., 0.5],
        ),
    ] {
        call(
            "flatten_deep_exr",
            json!({"source_path":edited,"source_channels":route,"path":flat}),
        )
        .unwrap();
        approx(&[pixels(&flat)[0]], &[want]);
    }
    // Density editing did not alter identities/depths. Split selected passes
    // and rejoin with the ORIGINAL unedited utility planes; exact bytes.
    let color = d.path("color.exr");
    let util = d.path("util.exr");
    let joined = d.path("joined.exr");
    call("extract_deep_channels",json!({"source_path":edited,"channels":["sample.ID","Z","ZBack","A","R","G","B","lighting.R","lighting.G","lighting.B"],"preserve_color_metadata":true,"metadata_keys":["studio.sampleDictionary"],"path":color})).unwrap();
    call("extract_deep_channels",json!({"source_path":src,"source_part_index":0,"channels":["sample.ID","Z","ZBack","utility.nan","utility.half"],"preserve_color_metadata":true,"metadata_keys":["studio.sampleDictionary"],"path":util})).unwrap();
    let r=call("join_deep_channels",json!({"inputs":[{"source_path":color},{"source_path":util}],"anchors":JOIN_ANCHORS,"metadata_keys":["studio.sampleDictionary"],"path":joined})).unwrap();
    assert_eq!(r["reordered_pixels"], 0);
    assert_eq!(fs::read(joined).unwrap(), fs::read(&edited).unwrap());
}
#[test]
fn deep_density_zero_identity_and_half_matte_are_explicit_and_lossless_where_unedited() {
    let d = Dir::new();
    let src = fixture("density.exr");
    let original = d.path("original.exr");
    let output = d.path("output.exr");
    let scan = d.path("scan.exr");
    call("extract_deep_channels",json!({"source_path":src,"source_part_index":0,"path":original,"metadata_keys":["studio.sampleDictionary"]})).unwrap();
    let before = native_scan(&original, 4, 2);
    let r=call("remap_deep_density",json!({"source_path":src,"source_part_index":0,"path":output,"opacity_channel":"A","color_passes":density_passes(),"density_scale":1,"metadata_keys":["studio.sampleDictionary"]})).unwrap();
    assert_eq!(r["identity"], true);
    assert_eq!(r["density_remapped_samples"], 0);
    assert_eq!(r["promoted_half_channels"], json!([]));
    assert_eq!(fs::read(&original).unwrap(), fs::read(&output).unwrap());
    let r=call("remap_deep_density",json!({"source_path":src,"source_part_index":0,"path":output,"opacity_channel":"A","color_passes":density_passes(),"density_scale":0,"scope":"all_samples","tile_size":[3,2],"metadata_keys":["studio.sampleDictionary"]})).unwrap();
    assert_eq!(r["density_remapped_samples"], 12);
    assert_eq!(r["output_deep_samples"], 12);
    call(
        "extract_deep_channels",
        json!({"source_path":output,"path":scan,"metadata_keys":["studio.sampleDictionary"]}),
    )
    .unwrap();
    let after = native_scan(&scan, 4, 2);
    let semantic = ["A", "R", "G", "B", "lighting.R", "lighting.G", "lighting.B"];
    assert_native_unedited(&before, &after, &semantic);
    for (p, row) in after.1.iter().enumerate() {
        for j in 0..row.len() {
            for name in semantic {
                assert_eq!(density_value(&after.0, &after.1, p, j, name), 0.);
            }
        }
    }
    call("extract_deep_channels",json!({"source_path":src,"source_part_index":1,"path":original,"metadata_keys":["studio.sampleDictionary"]})).unwrap();
    let before = native_scan(&original, 4, 2);
    let r=call("remap_deep_density",json!({"source_path":src,"source_part_index":1,"path":output,"role":"holdout","opacity_channel":"A","density_scale":2,"scope":"all_samples","tile_size":[3,2],"metadata_keys":["studio.sampleDictionary"]})).unwrap();
    assert_eq!(r["promoted_half_channels"], json!(["A"]));
    assert_eq!(r["output_deep_samples"], 3);
    call(
        "extract_deep_channels",
        json!({"source_path":output,"path":scan,"metadata_keys":["studio.sampleDictionary"]}),
    )
    .unwrap();
    let after = native_scan(&scan, 4, 2);
    assert_native_unedited(&before, &after, &["A"]);
    for (i, a) in [(0, 0.9375), (2, 0.75), (5, 1.)] {
        assert_eq!(density_value(&after.0, &after.1, i, 0, "A"), a);
    }
}
#[test]
fn deep_density_selected_nonfinite_wrong_semantics_and_overflow_fail_closed() {
    let d = Dir::new();
    let src = fixture("density.exr");
    let dst = d.path("master.exr");
    fs::write(&dst, b"previous master").unwrap();
    let base = json!({"source_path":src,"source_part_index":0,"path":dst,"opacity_channel":"A","color_passes":density_passes(),"density_scale":0.5});
    for (key, value) in [
        ("density_scale", json!(-1)),
        ("density_scale", json!(65)),
        ("scope", json!("bad")),
        ("color_passes", json!([])),
        ("color_passes", json!([{"r":"R","g":"G","b":"A"}])),
        ("color_passes", json!([{"r":"Z","g":"G","b":"B"}])),
        ("color_passes", json!([{"r":"R","g":"G","b":"sample.ID"}])),
        ("color_passes", json!([{"r":"utility.nan","g":"G","b":"B"}])),
        ("opacity_channel", json!("metadata.no_alpha")),
        ("opacity_channel", json!("sample.ID")),
        ("opacity_channel", json!("Z")),
        ("opacity_channel", json!("lighting.R")),
        ("tile_size", json!([0, 1])),
        ("metadata_keys", json!(["missing"])),
        ("path", json!(src)),
    ] {
        let mut q = base.clone();
        q[key] = value;
        assert!(call("remap_deep_density", q).is_err(), "{key}");
        assert_eq!(fs::read(&dst).unwrap(), b"previous master");
    }
    let e=call("remap_deep_density",json!({"source_path":src,"source_part_index":0,"path":dst,"role":"holdout","opacity_channel":"A","density_scale":0.5})).unwrap_err();
    assert!(e.contains("corresponding RGB"), "{e}");
    assert_eq!(fs::read(&dst).unwrap(), b"previous master");
    // A finite original emissive volume can overflow after amplification.
    let bad = d.path("bad.exr");
    let mut bytes = fs::read(fixture("beauty.exr")).unwrap();
    let table = attr(&bytes, "").0;
    let off = u64::from_le_bytes(bytes[table..table + 8].try_into().unwrap()) as usize;
    bytes[off + 40..off + 44].copy_from_slice(&0f32.to_le_bytes());
    bytes[off + 60..off + 64].copy_from_slice(&f32::MAX.to_le_bytes());
    fs::write(&bad, &bytes).unwrap();
    let e=call("remap_deep_density",json!({"source_path":bad,"path":dst,"opacity_channel":"A","color_passes":[{"r":"R","g":"G","b":"B"}],"density_scale":64})).unwrap_err();
    assert!(e.contains("float32 range"), "{e}");
    assert_eq!(fs::read(&dst).unwrap(), b"previous master");
    // Identity mode still validates every selected optical value.
    bytes[off + 40..off + 44].copy_from_slice(&f32::NAN.to_le_bytes());
    fs::write(&bad, &bytes).unwrap();
    assert!(call("remap_deep_density",json!({"source_path":bad,"path":dst,"opacity_channel":"A","color_passes":[{"r":"R","g":"G","b":"B"}],"density_scale":1})).is_err());
    assert_eq!(fs::read(&dst).unwrap(), b"previous master");
    let mut ss = Session::new();
    ss.resource_limits.memory_bytes = 9 << 20;
    assert!(dispatch(&mut ss, "remap_deep_density", &base).is_err());
    assert_eq!(fs::read(&dst).unwrap(), b"previous master");
}

fn visibility_args(src: &Path, dst: &Path) -> Value {
    json!({"source_path":src,"source_part_index":0,"path":dst,"opacity_channel":"A","visibility_channel":"vis.weight","visible_alpha_channel":"vis.alpha","metadata_keys":["studio.sampleDictionary"]})
}
#[test]
fn original_deep_visibility_native_bits_and_flat_reconstruction() {
    let d = Dir::new();
    let src = fixture("density.exr");
    let original = d.path("original.exr");
    let output = d.path("visibility.exr");
    let scan = d.path("scan.exr");
    let flat = d.path("flat.exr");
    call("extract_deep_channels",json!({"source_path":src,"source_part_index":0,"path":original,"metadata_keys":["studio.sampleDictionary"]})).unwrap();
    let before = native_scan(&original, 4, 2);
    for hold in [false, true] {
        let mut args = visibility_args(&src, &output);
        if hold {
            args["holdout"] = json!({"source_path":src,"part_index":1,"opacity_channel":"A"});
            args["tile_size"] = json!([3, 1]);
        }
        let r = call("annotate_deep_visibility", args).unwrap();
        assert_eq!(r["output_deep_samples"], 12);
        assert_eq!(r["holdout_samples"], if hold { 3 } else { 0 });
        assert_eq!(r["native_original_bits_preserved"], true);
        assert_eq!(r["data_window"], json!([-2, 3, 1, 4]));
        assert_eq!(r["display_window"], json!([-4, 0, 1, 5]));
        assert_eq!(
            r["stored_zero_weight_samples"].as_u64().unwrap()
                + r["stored_unit_weight_samples"].as_u64().unwrap()
                + r["stored_partial_weight_samples"].as_u64().unwrap(),
            12
        );
        call(
            "extract_deep_channels",
            json!({"source_path":output,"path":scan,"metadata_keys":["studio.sampleDictionary"]}),
        )
        .unwrap();
        let after = native_scan(&scan, 4, 2);
        assert_eq!(after.0.len(), before.0.len() + 2);
        for (i, c) in before.0.iter().enumerate() {
            let j = after
                .0
                .iter()
                .position(|other| other.name == c.name)
                .unwrap();
            assert_eq!(c, &after.0[j]);
            for (p, q) in before.1.iter().zip(&after.1) {
                assert_eq!(p.len(), q.len());
                for (a, b) in p.iter().zip(q) {
                    assert_eq!(a[i], b[j]);
                }
            }
        }
        for name in ["vis.alpha", "vis.weight"] {
            let c = after.0.iter().find(|c| c.name == name).unwrap();
            assert_eq!(c.kind, 2);
            assert_eq!(c.p_linear, 1);
        }
        let get = |p, j, n| density_value(&after.0, &after.1, p, j, n);
        // Opaque coincident surfaces keep both identities and share 1/2.
        assert_eq!(get(4, 0, "vis.weight"), 0.5);
        assert_eq!(get(4, 1, "vis.weight"), 0.5);
        assert_eq!(get(4, 2, "vis.weight"), 0.);
        // Explicit holdout opacity in a co-located homogeneous slab; beauty
        // alpha=.75, optical depth doubles, visible beauty alpha=.46875.
        assert_eq!(get(0, 0, "vis.weight"), if hold { 0.625 } else { 1. });
        assert_eq!(get(0, 0, "vis.alpha"), if hold { 0.46875 } else { 0.75 });
        assert_eq!(get(2, 0, "vis.weight"), if hold { 0.75 } else { 1. }); // alpha-zero emission
        assert_eq!(get(2, 0, "vis.alpha"), 0.);
        // The primary tiny-alpha volume is interrupted by an opaque matte
        // at 3/4 of its length; use expm1 rather than 1-exp(-tiny tau).
        assert_eq!(get(5, 0, "vis.weight"), if hold { 0.75 } else { 1. });
        let mut args = json!({"source_path":src,"source_part_index":0,"source_channels":{"r":"R","g":"G","b":"B","a":"A"},"path":flat});
        if hold {
            args["holdout_path"] = json!(src);
            args["holdout_part_index"] = json!(1);
            args["holdout_channels"] = json!({"a":"A"});
        }
        call(
            if hold {
                "holdout_deep_exr"
            } else {
                "flatten_deep_exr"
            },
            args,
        )
        .unwrap();
        let mut expected = Vec::new();
        for (p, row) in after.1.iter().enumerate() {
            let mut v = [0f64; 4];
            for j in 0..row.len() {
                let w = f64::from(get(p, j, "vis.weight"));
                for (sum, ch) in v.iter_mut().take(3).zip(["R", "G", "B"]) {
                    *sum += w * f64::from(get(p, j, ch));
                }
                v[3] += f64::from(get(p, j, "vis.alpha"));
            }
            expected.push(v.map(|x| x as f32));
        }
        approx(&pixels(&flat), &expected);
    }
}
#[test]
fn deep_visibility_shifted_matte_and_exact_native_output_is_transactional() {
    let d = Dir::new();
    let src = fixture("visibility.exr");
    let output = d.path("visibility.exr");
    let mut a = visibility_args(&src, &output);
    a["holdout"] = json!({"source_path":src,"part_index":1,"opacity_channel":"A"});
    let r = call("annotate_deep_visibility", a.clone()).unwrap();
    assert_eq!(r["data_window"], json!([-2, 3, 1, 4]));
    let samples = native_scan(&output, 4, 2);
    let get = |p, j, n| density_value(&samples.0, &samples.1, p, j, n);
    // Independent explicit point/opaque-volume cases in genuinely shifted
    // matte registration; pixel position indexing is absolute, not relative.
    assert_eq!(get(1, 0, "vis.weight"), 1. / 3.);
    assert_eq!(get(1, 1, "vis.weight"), 1. / 3.);
    assert_eq!(get(1, 2, "vis.weight"), 0.);
    assert_eq!(get(2, 0, "vis.weight"), 0.25);
    assert_eq!(get(2, 1, "vis.weight"), 1.);
    assert_eq!(get(2, 2, "vis.weight"), 0.);
    assert_eq!(get(7, 0, "vis.weight"), 1.);
    let good = fs::read(&output).unwrap();
    for (key, value) in [
        ("visibility_channel", json!("A")),
        ("visibility_channel", json!("sample.ID")),
        ("visibility_channel", json!("vis.alpha")),
        ("visibility_channel", json!("\u{0000}")),
        ("opacity_channel", json!("Z")),
        ("opacity_channel", json!("sample.ID")),
        ("tile_size", json!([0, 2])),
        ("metadata_keys", json!(["missing"])),
        ("path", json!(src)),
    ] {
        let mut q = a.clone();
        q[key] = value;
        assert!(call("annotate_deep_visibility", q).is_err(), "{key}");
        assert_eq!(fs::read(&output).unwrap(), good);
    }
    let mut q = a.clone();
    q["holdout"]["opacity_channel"] = json!("missing");
    assert!(call("annotate_deep_visibility", q).is_err());
    // Corrupt an opacity sample on a matte-only row OUTSIDE primary data.
    // All selected matte samples, not merely those contributing visibility,
    // must pass physical validation before replacing a previous output.
    let matte = d.path("matte.exr");
    call(
        "extract_deep_channels",
        json!({"source_path":src,"source_part_index":1,"channels":["A","Z","ZBack"],"path":matte}),
    )
    .unwrap();
    let mut bytes = fs::read(&matte).unwrap();
    let table = attr(&bytes, "").0;
    let offset = u64::from_le_bytes(bytes[table..table + 8].try_into().unwrap()) as usize;
    let count_bytes =
        u64::from_le_bytes(bytes[offset + 4..offset + 12].try_into().unwrap()) as usize;
    let alpha = offset + 28 + count_bytes;
    bytes[alpha..alpha + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    fs::write(&matte, bytes).unwrap();
    q = a.clone();
    q["holdout"] = json!({"source_path":matte,"opacity_channel":"A"});
    let e = call("annotate_deep_visibility", q).unwrap_err();
    assert!(e.contains("nonfinite"), "{e}");
    assert_eq!(fs::read(&output).unwrap(), good);
    let mut ss = Session::new();
    ss.resource_limits.max_samples = r["source_samples"].as_u64().unwrap();
    let e = dispatch(&mut ss, "annotate_deep_visibility", &a).unwrap_err();
    assert!(e.contains("aggregate deep visibility"), "{e}");
    assert_eq!(fs::read(&output).unwrap(), good);
}

// Independent decoder for the actual named FLOAT flat data channels. No
// EXR display transform or normalizing ID conversion on this proof path.
fn named_flat_planes(
    path: &Path,
    w: usize,
    h: usize,
    ymin: i32,
) -> (
    std::collections::BTreeMap<String, Vec<f32>>,
    std::collections::BTreeMap<String, u8>,
) {
    let raw = fs::read(path).unwrap();
    let word = |i: usize| u32::from_le_bytes(raw[i..i + 4].try_into().unwrap());
    let qword = |i: usize| u64::from_le_bytes(raw[i..i + 8].try_into().unwrap());
    assert_eq!(word(4) & 0x800, 0, "mask must be a flat EXR");
    assert_eq!(raw[attr(&raw, "compression").0], 0);
    let (mut i, len) = attr(&raw, "channels");
    let end = i + len;
    let mut names = Vec::new();
    let mut linear = Vec::new();
    while raw[i] != 0 {
        let n = raw[i..end].iter().position(|v| *v == 0).unwrap();
        names.push(String::from_utf8(raw[i..i + n].to_vec()).unwrap());
        i += n + 1;
        assert_eq!(word(i), 2);
        assert!(raw[i + 4] <= 1);
        linear.push(raw[i + 4]);
        assert_eq!(word(i + 8), 1);
        assert_eq!(word(i + 12), 1);
        i += 16;
    }
    assert_eq!(i + 1, end);
    assert!(names.windows(2).all(|v| v[0] < v[1]));
    let table = attr(&raw, "").0;
    let mut maps = vec![Vec::new(); names.len()];
    for y in 0..h {
        let off = qword(table + 8 * y) as usize;
        assert_eq!(word(off) as i32, ymin + y as i32);
        assert_eq!(word(off + 4) as usize, w * names.len() * 4);
        for (j, p) in maps.iter_mut().enumerate() {
            for x in 0..w {
                p.push(f32::from_bits(word(off + 8 + (j * w + x) * 4)));
            }
        }
    }
    let flags = names.iter().cloned().zip(linear).collect();
    (names.into_iter().zip(maps).collect(), flags)
}
fn scalar_masks(
    path: &Path,
    w: usize,
    h: usize,
    ymin: i32,
) -> std::collections::BTreeMap<String, Vec<f32>> {
    let (maps, flags) = named_flat_planes(path, w, h, ymin);
    assert!(flags.values().all(|p| *p == 1));
    let raw = fs::read(path).unwrap();
    let (i, n) = attr(&raw, "colorInteropID");
    assert_eq!(&raw[i..i + n], b"data");
    maps
}

fn uint_matte_groups() -> Value {
    json!([{ "channel":"A","ids":["0xffffffff","0x01000001","0xdeadbeef","0x00000000"]},
        {"channel":"hero.mask","ids":["0xffffffff"]},{"channel":"props.mask","ids":["0x01000001"]},
        {"channel":"joined.mask","ids":["0xffffffff","0x01000001"]},{"channel":"absent.mask","ids":["0x12345678"]}])
}
fn float_matte_groups() -> Value {
    json!([{ "channel":"A","ids":["0x7fc01234","0x80000000","0x00000000","0x7fc05678","0x7f800000"]},
        {"channel":"negativeZero.mask","ids":["0x80000000"]},{"channel":"positiveZero.mask","ids":["0x00000000"]},
        {"channel":"nanFirst.mask","ids":["0x7fc01234"]},{"channel":"nanSecond.mask","ids":["0x7fc05678"]},{"channel":"inf.mask","ids":["0x7f800000"]}])
}
fn id_matte_args(src: &Path, path: &Path, float: bool) -> Value {
    json!({"source_path":src,"source_part_index":0,"path":path,"opacity_channel":"A","id_channel":if float{"object.floatBits"}else{"object.ID"},"id_domain":if float{"float32_bits"}else{"uint32"},"groups":if float{float_matte_groups()}else{uint_matte_groups()},"metadata_keys":["studio.sampleDictionary"]})
}
#[test]
fn deep_id_mattes_exact_native_labels_and_visible_sum_in_actual_output() {
    let d = Dir::new();
    let src = fixture("id_mattes.exr");
    let original = fs::read(&src).unwrap();
    let output = d.path("mattes.exr");
    let annotation = d.path("visible.exr");
    let flat = d.path("flat.exr");
    for (float, hold) in [(false, false), (false, true), (true, true)] {
        let mut q = id_matte_args(&src, &output, float);
        let mut vis = visibility_args(&src, &annotation);
        if hold {
            let h = json!({"source_path":src,"part_index":1,"opacity_channel":"A"});
            q["holdout"] = h.clone();
            vis["holdout"] = h;
        }
        let r = call("render_deep_id_mattes", q.clone()).unwrap();
        assert_eq!(r["source_samples"], 17);
        assert_eq!(r["holdout_samples"], if hold { 7 } else { 0 });
        assert_eq!(r["deep_output"], false);
        assert_eq!(r["data_window"], json!([-2, 3, 1, 4]));
        assert_eq!(r["display_window"], json!([-4, 0, 1, 5]));
        assert_eq!(fs::read(&src).unwrap(), original);
        let masks = scalar_masks(&output, 4, 2, 3);
        let raw = fs::read(&output).unwrap();
        let (i, n) = attr(&raw, "kimoDeepIdMatte");
        let manifest: Value = serde_json::from_slice(&raw[i..i + n]).unwrap();
        assert_eq!(manifest["id_domain"], q["id_domain"]);
        assert_eq!(manifest["id_channel"], q["id_channel"]);
        call("annotate_deep_visibility", vis).unwrap();
        let (channels, samples) = native_scan(&annotation, 4, 2);
        let id = channels
            .iter()
            .position(|c| c.name == q["id_channel"].as_str().unwrap())
            .unwrap();
        let a = channels.iter().position(|c| c.name == "vis.alpha").unwrap();
        // Cross-check every group and pixel by selecting the exact raw word
        // in each original list and independently summing its visible alpha.
        for g in q["groups"].as_array().unwrap() {
            let name = g["channel"].as_str().unwrap();
            let ids: Vec<u32> = g["ids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| u32::from_str_radix(&v.as_str().unwrap()[2..], 16).unwrap())
                .collect();
            for (p, row) in samples.iter().enumerate() {
                let expected = row
                    .iter()
                    .filter(|s| ids.contains(&s[id]))
                    .map(|s| f64::from(f32::from_bits(s[a])))
                    .sum::<f64>() as f32;
                assert!(
                    (masks[name][p] - expected).abs() <= expected.abs() * 2e-6 + 1e-27,
                    "{name} {p}"
                );
            }
        }
        // Actual compositor flat beauty alpha must equal the group of ALL
        // original identity words; holdout union is larger/shifted.
        let mut flatten = json!({"source_path":src,"source_part_index":0,"source_channels":{"r":"R","g":"G","b":"B","a":"A"},"path":flat});
        if hold {
            flatten["holdout_path"] = json!(src);
            flatten["holdout_part_index"] = json!(1);
            flatten["holdout_channels"] = json!({"a":"A"});
        }
        call(
            if hold {
                "holdout_deep_exr"
            } else {
                "flatten_deep_exr"
            },
            flatten,
        )
        .unwrap();
        let px = pixels(&flat);
        for y in 0..2 {
            for x in 0..4 {
                let pos = if hold { (y + 1) * 5 + x + 1 } else { y * 4 + x };
                assert!((masks["A"][y * 4 + x] - px[pos][3]).abs() < 2e-6);
            }
        }
        if !float {
            // same-depth opaque original beauty samples and matte: exactly
            // one third each; do NOT average IDs or count them as two opaque
            // successive samples. Multiple repeated hero labels sum.
            let cover = if hold { 1. / 3. } else { 0.5 };
            assert_eq!(masks["hero.mask"][1], cover);
            assert_eq!(masks["props.mask"][1], cover);
            assert_eq!(masks["joined.mask"][1], cover * 2.);
            assert_eq!(masks["hero.mask"][2], if hold { 0.25 } else { 0.5 });
            assert!(masks["absent.mask"].iter().all(|a| *a == 0.));
            assert_eq!(
                r["groups"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|g| g["channel"] == "absent.mask")
                    .unwrap()["matched_samples"],
                0
            );
            let hero = &masks["hero.mask"];
            let props = &masks["props.mask"];
            for i in 0..8 {
                assert!((masks["joined.mask"][i] - hero[i] - props[i]).abs() < 1e-7);
            }
            // Named scalar coverage can be routed into the actual flat EXR
            // data extraction path for EC/other consumers; no color mapping.
            let routed = d.path("routed.exr");
            call("extract_exr_channels",json!({"source_path":output,"path":routed,"part_index":0,"channels":{"r":"hero.mask","g":"hero.mask","b":"hero.mask"},"domain":"data"})).unwrap();
            assert_eq!(pixels(&routed)[3 * 6 + 3], [cover, cover, cover, 1.]);
        } else {
            assert_ne!(masks["negativeZero.mask"], masks["positiveZero.mask"]);
            assert_eq!(masks["negativeZero.mask"][1], 1. / 3.);
            assert_eq!(masks["positiveZero.mask"][1], 1. / 3.);
            assert!((masks["nanSecond.mask"][3] - 1e-20).abs() < 1e-27);
            // Alpha-zero emission may contribute signed RGB but is not
            // geometric/visible-alpha coverage; ID membership is still exact.
            assert_eq!(masks["inf.mask"][3], 0.);
        }
    }
}
#[test]
fn deep_id_mattes_fail_closed_on_identity_schema_and_aggregate_limits() {
    let d = Dir::new();
    let src = fixture("id_mattes.exr");
    let output = d.path("master.exr");
    let mut q = id_matte_args(&src, &output, false);
    q["holdout"] = json!({"source_path":src,"part_index":1,"opacity_channel":"A"});
    call("render_deep_id_mattes", q.clone()).unwrap();
    let good = fs::read(&output).unwrap();
    // All 32 bits of the group-membership map and the long-channel-name
    // regular OpenEXR flag are exercised by an actual generated file.
    let wide = d.path("wide.exr");
    let mut many = q.clone();
    many["path"] = json!(wide);
    let groups:Vec<_>=(0..32).map(|i|json!({"channel":format!("coverage.object.identity.long.channel.name.{i:02}"),"ids":["0xffffffff"]})).collect();
    many["groups"] = json!(groups);
    let r = call("render_deep_id_mattes", many).unwrap();
    assert_eq!(r["groups"].as_array().unwrap().len(), 32);
    let expected = scalar_masks(&output, 4, 2, 3)["hero.mask"].clone();
    for mask in scalar_masks(&wide, 4, 2, 3).values() {
        assert_eq!(mask, &expected);
    }
    let wb = fs::read(&wide).unwrap();
    assert_ne!(u32::from_le_bytes(wb[4..8].try_into().unwrap()) & 0x400, 0);
    for (key, value) in [
        ("id_domain", json!("float32_bits")),
        ("id_domain", json!("guess")),
        ("id_channel", json!("utility.half")),
        ("id_channel", json!("A")),
        ("id_channel", json!("Z")),
        ("id_channel", json!("missing")),
        ("opacity_channel", json!("object.ID")),
        ("groups", json!([])),
        ("groups", json!([{"channel":"foo","ids":[1]}])),
        ("groups", json!([{"channel":"foo","ids":["0x1"]}])),
        (
            "groups",
            json!([{"channel":"foo","ids":["0xffffffff","0xFFFFFFFF"]}]),
        ),
        (
            "groups",
            json!([{"channel":"foo","ids":["0xffffffff"]},{"channel":"foo","ids":["0xdeadbeef"]}]),
        ),
        (
            "groups",
            json!([{"channel":"bad/name","ids":["0xffffffff"]}]),
        ),
        ("path", json!(src)),
        ("metadata_keys", json!(["missing"])),
    ] {
        let mut a = q.clone();
        a[key] = value;
        assert!(call("render_deep_id_mattes", a).is_err(), "{key}");
        assert_eq!(fs::read(&output).unwrap(), good);
    }
    let mut ss = Session::new();
    ss.resource_limits.max_samples = 17;
    let error = dispatch(&mut ss, "render_deep_id_mattes", &q).unwrap_err();
    assert!(error.contains("aggregate deep visibility"), "{error}");
    assert_eq!(fs::read(&output).unwrap(), good);
    let mut ss = Session::new();
    ss.resource_limits.memory_bytes = 12 << 20;
    assert!(dispatch(&mut ss, "render_deep_id_mattes", &q).is_err());
    assert_eq!(fs::read(&output).unwrap(), good);
}

fn contribution_args(src: &Path, path: &Path, include_total: bool) -> Value {
    json!({"plates":[{"source_path":src,"part_index":0,"label":"character"},{"source_path":src,"part_index":1,"label":"fill","channels":{"r":"comp.R","g":"comp.G","b":"comp.B","a":"comp.A"}},{"source_path":src,"part_index":2,"label":"emission"}],
        "holdouts":[{"source_path":src,"part_index":3,"label":"foreground"},{"source_path":src,"part_index":4,"label":"set","channels":{"a":"matte.A"}}],"path":path,"include_total":include_total})
}
#[test]
fn original_stack_named_contributions_holdout_absorption_and_ray_transmittance() {
    let d = Dir::new();
    let src = fixture("contribution_stack.exr");
    let source = fs::read(&src).unwrap();
    let output = d.path("breakdown.exr");
    let q = contribution_args(&src, &output, true);
    let r = call("render_deep_stack_contributions", q.clone()).unwrap();
    assert_eq!(r["format"], "scanlineimage");
    assert_eq!(r["beauty_count"], 3);
    assert_eq!(r["holdout_count"], 2);
    assert_eq!(r["data_window"], json!([-3, 2, 0, 4]));
    assert_eq!(r["display_window"], json!([-4, 0, 1, 5]));
    assert_eq!(r["output_channels"].as_array().unwrap().len(), 19);
    let (planes, flags) = named_flat_planes(&output, 4, 3, 2);
    for (name, &linear) in &flags {
        assert_eq!(
            linear,
            if name == "A" || name.ends_with(".A") || name == "ray.T" {
                1
            } else {
                0
            }
        );
    }
    let bytes = fs::read(&output).unwrap();
    let (i, n) = attr(&bytes, "colorInteropID");
    assert_eq!(&bytes[i..i + n], b"lin_rec709_scene");
    let (i, n) = attr(&bytes, "kimoDeepStackContributions");
    let manifest: Value = serde_json::from_slice(&bytes[i..i + n]).unwrap();
    assert_eq!(manifest["layers"].as_array().unwrap().len(), 5);
    let get = |name: &str, i| planes[name][i];
    // Three beauty opaque points and a coincident opaque holdout. Each
    // receives exactly one quarter of the same ray; holdout emits no RGB.
    for (label, c, want) in [
        ("character", "R", 0.75),
        ("fill", "G", 1.5),
        ("emission", "B", 2.25),
    ] {
        assert_eq!(get(&format!("{label}.{c}"), 5), want);
        assert_eq!(get(&format!("{label}.A"), 5), 0.25);
    }
    assert_eq!(get("set.A", 5), 0.25);
    assert_eq!(get("foreground.A", 5), 0.);
    assert_eq!(get("A", 5), 0.75);
    assert_eq!(get("ray.T", 5), 0.);
    // Signed zero-alpha emission survives multiple independent holdout points
    // while only their own visible absorption consumes ray opacity.
    assert_eq!(get("R", 6), 3.5);
    assert_eq!(get("G", 6), -0.875);
    assert_eq!(get("B", 6), 1.);
    assert_eq!(get("A", 6), 0.);
    assert_eq!(get("foreground.A", 6), 0.5);
    assert_eq!(get("set.A", 6), 0.125);
    assert_eq!(get("ray.T", 6), 0.375);
    // Shifted union overscan: pure emitter, holdout-only and empty pixels.
    assert_eq!(get("emission.R", 0), 8.);
    assert_eq!(get("A", 0), 0.);
    assert_eq!(get("ray.T", 0), 1.);
    assert_eq!(get("set.A", 1), 0.5);
    assert_eq!(get("A", 1), 0.);
    assert_eq!(get("ray.T", 1), 0.5);
    assert_eq!(get("ray.T", 2), 1.);
    assert_eq!(get("A", 2), 0.);
    // Remaining overlapping homogeneous volume case checked by independent
    // direct depth quadrature of each original layer, not serialized bins.
    for label in ["character", "fill", "emission"] {
        assert!((get(&format!("{label}.A"), 10) - 0.28177346).abs() < 2e-6);
    }
    assert!((get("set.A", 10) - 0.092179608).abs() < 2e-6);
    for p in 0..12 {
        for c in ["R", "G", "B", "A"] {
            let result: f32 = ["character", "fill", "emission"]
                .iter()
                .map(|label| get(&format!("{label}.{c}"), p))
                .sum();
            assert!((get(c, p) - result).abs() < 2e-6);
        }
        let sum: f32 = ["character", "fill", "emission", "foreground", "set"]
            .iter()
            .map(|label| get(&format!("{label}.A"), p))
            .sum();
        assert!((sum + get("ray.T", p) - 1.).abs() < 2e-6);
    }
    // Independent actual optical flatten from the original stack (no named
    // layer output) must reconstruct the full beauty total.
    let simplify = |key: &str| {
        q[key]
            .as_array()
            .unwrap()
            .iter()
            .cloned()
            .map(|mut v| {
                v.as_object_mut().unwrap().remove("label");
                v
            })
            .collect::<Vec<_>>()
    };
    let flat = d.path("flat.exr");
    call(
        "flatten_deep_stack",
        json!({"plates":simplify("plates"),"holdouts":simplify("holdouts"),"path":flat}),
    )
    .unwrap();
    let expected: Vec<_> = (0..12)
        .map(|p| [get("R", p), get("G", p), get("B", p), get("A", p)])
        .collect();
    approx(&pixels(&flat), &expected);
    let mut passes = q.clone();
    passes["include_total"] = json!(false);
    passes["transmittance_channel"] = json!("optical.remaining");
    call("render_deep_stack_contributions", passes).unwrap();
    let (only, _) = named_flat_planes(&output, 4, 3, 2);
    for c in ["R", "G", "B", "A"] {
        assert!(!only.contains_key(c));
    }
    assert_eq!(only["optical.remaining"], planes["ray.T"]);
    for (n, p) in &only {
        if n != "optical.remaining" {
            assert_eq!(p, &planes[n]);
        }
    }
    assert_eq!(fs::read(&src).unwrap(), source);
}
#[test]
fn deep_stack_contribution_schema_limits_and_float_overflow_preserve_output() {
    let d = Dir::new();
    let src = fixture("contribution_stack.exr");
    let output = d.path("master.exr");
    let q = contribution_args(&src, &output, true);
    call("render_deep_stack_contributions", q.clone()).unwrap();
    let good = fs::read(&output).unwrap();
    for (key, value) in [
        ("plates", json!([])),
        ("path", json!(src)),
        ("transmittance_channel", json!("set.A")),
        ("transmittance_channel", json!("R")),
        ("transmittance_channel", json!("bad/name")),
        ("tile_size", json!([2, 2])),
    ] {
        let mut a = q.clone();
        a[key] = value;
        assert!(call("render_deep_stack_contributions", a).is_err(), "{key}");
        assert_eq!(fs::read(&output).unwrap(), good);
    }
    for bad in ["character", "invalid/name", ""] {
        let mut a = q.clone();
        a["plates"][1]["label"] = json!(bad);
        assert!(call("render_deep_stack_contributions", a).is_err(), "{bad}");
        assert_eq!(fs::read(&output).unwrap(), good);
    }
    let mut a = q.clone();
    a["plates"][1]["channels"] = json!({"r":"R","g":"G","b":"B","a":"A"});
    assert!(call("render_deep_stack_contributions", a).is_err());
    let mut ss = Session::new();
    ss.resource_limits.max_samples = 8;
    assert!(dispatch(&mut ss, "render_deep_stack_contributions", &q).is_err());
    assert_eq!(fs::read(&output).unwrap(), good);
    // Input beauty declares a display/nonlinear color ID; the new HDR
    // contribution operator must not silently label its samples scene-linear.
    let bad_color = d.path("display_encoding.exr");
    let mut bytes = fs::read(&src).unwrap();
    let old = b"lin_rec709_scene";
    let replacement = b"srgb_rec709_disp";
    let at = bytes.windows(old.len()).position(|p| p == old).unwrap();
    bytes[at..at + old.len()].copy_from_slice(replacement);
    fs::write(&bad_color, bytes).unwrap();
    let e = call(
        "render_deep_stack_contributions",
        json!({"plates":[{"source_path":bad_color,"part_index":0,"label":"bad"}],"path":output}),
    )
    .unwrap_err();
    assert!(e.contains("scene-linear"), "{e}");
    assert_eq!(fs::read(&output).unwrap(), good);

    // 16 original plates, actual named 69-channel FLOAT EXR (64 plate RGBA,
    // 4 total, 1 trans). The same explicit input is a valid independent
    // contribution instance for this numerical symmetry proof.
    let many = d.path("max_stack.exr");
    let original = fixture("beauty.exr");
    let layers:Vec<_>=(0..16).map(|i|json!({"source_path":original,"label":format!("original_plate_contribution_long_name_{i:02}")})).collect();
    let result = call(
        "render_deep_stack_contributions",
        json!({"plates":layers,"path":many}),
    )
    .unwrap();
    assert_eq!(result["output_channels"].as_array().unwrap().len(), 69);
    let (map, _) = named_flat_planes(&many, 3, 2, 3);
    assert_eq!(map.len(), 69);
    for i in 0..16 {
        let name = format!("original_plate_contribution_long_name_{i:02}.A");
        assert_eq!(
            map[&name],
            map["original_plate_contribution_long_name_00.A"]
        );
    }
    let wide = fs::read(&many).unwrap();
    assert_ne!(
        u32::from_le_bytes(wide[4..8].try_into().unwrap()) & 0x400,
        0
    );
    let mut too_many = layers.clone();
    too_many.push(json!({"source_path":original,"label":"overflow"}));
    assert!(call(
        "render_deep_stack_contributions",
        json!({"plates":too_many,"path":output})
    )
    .is_err());
    assert_eq!(fs::read(&output).unwrap(), good);

    // Engine must refuse a total FLOAT overflow, even though each separate
    // plate's original signed HDR contribution is representable. With no
    // total requested the two independently useful AOVs are valid.
    let src = d.path("hdr.exr");
    let mut bytes = fs::read(fixture("beauty.exr")).unwrap();
    let table = attr(&bytes, "").0;
    let off = u64::from_le_bytes(bytes[table..table + 8].try_into().unwrap()) as usize;
    bytes[off + 40..off + 44].copy_from_slice(&0f32.to_le_bytes());
    bytes[off + 60..off + 64].copy_from_slice(&f32::MAX.to_le_bytes());
    fs::write(&src, bytes).unwrap();
    let hdr = d.path("hdr_aovs.exr");
    let mut args = json!({"plates":[{"label":"one","source_path":src},{"label":"two","source_path":src}],"path":hdr,"include_total":false});
    call("render_deep_stack_contributions", args.clone()).unwrap();
    let (p, _) = named_flat_planes(&hdr, 3, 2, 3);
    assert_eq!(p["one.R"][0], f32::MAX);
    assert_eq!(p["two.R"][0], f32::MAX);
    let keep = fs::read(&hdr).unwrap();
    args["include_total"] = json!(true);
    let e = call("render_deep_stack_contributions", args).unwrap_err();
    assert!(e.contains("float32 RGBA range"), "{e}");
    assert_eq!(fs::read(&hdr).unwrap(), keep);
}

#[test]
fn deep_contribution_total_retains_signed_hdr_cancellation_residual() {
    let d = Dir::new();
    let src = fixture("contribution_cancel.exr");
    let output = d.path("cancel.exr");
    let flat = d.path("flat.exr");
    let q = json!({"plates":[{"label":"positive","source_path":src,"part_index":0},{"label":"negative","source_path":src,"part_index":1}],"path":output});
    call("render_deep_stack_contributions", q.clone()).unwrap();
    let (maps, _) = named_flat_planes(&output, 1, 1, 3);
    assert_eq!(maps["positive.R"], vec![f32::MAX]);
    assert_eq!(maps["negative.R"], vec![-f32::MAX]);
    assert_eq!(maps["positive.R"][0] + maps["negative.R"][0], 0.);
    assert_eq!(maps["R"], vec![1.]);
    assert_eq!(maps["A"], vec![0.]);
    assert_eq!(maps["positive.A"], vec![0.]);
    assert_eq!(maps["negative.A"], vec![0.]);
    assert_eq!(maps["ray.T"], vec![1.]);
    call("flatten_deep_stack",json!({"plates":[{"source_path":src,"part_index":0},{"source_path":src,"part_index":1}],"path":flat})).unwrap();
    assert_eq!(pixels(&flat), vec![[1., 0., 0., 0.]]);
    // The exact native total and its cancellation compensation cannot be
    // reconstructed from the separately serialized FLOAT contribution AOVs.
    let mut passes = q;
    passes["include_total"] = json!(false);
    call("render_deep_stack_contributions", passes).unwrap();
    let (maps, _) = named_flat_planes(&output, 1, 1, 3);
    assert!(!maps.contains_key("R"));
    assert_eq!(maps["positive.R"], vec![f32::MAX]);
    assert_eq!(maps["negative.R"], vec![-f32::MAX]);
}

#[test]
fn deep_contribution_color_alias_contract_is_explicit_and_legacy_unchanged() {
    let d = Dir::new();
    let src = fixture("contribution_color_contract.exr");
    let dst = d.path("color.exr");
    let q = |part| json!({"plates":[{"source_path":src,"part_index":part,"label":"beauty"}],"path":dst});
    call("render_deep_stack_contributions", q(0)).unwrap();
    let bytes = fs::read(&dst).unwrap();
    let (i, n) = attr(&bytes, "colorInteropID");
    assert_eq!(&bytes[i..i + n], b"lin_mystudio_scene");
    let (i, n) = attr(&bytes, "ocioColorSpace");
    assert_eq!(&bytes[i..i + n], b"lin_mystudio_scene");
    for (part, expected) in [
        (1, "nonlinear or ambiguous"),
        (2, "contradict"),
        (4, "nonlinear or ambiguous"),
    ] {
        let error = call("render_deep_stack_contributions", q(part)).unwrap_err();
        assert!(error.contains(expected), "{error}");
        assert_eq!(fs::read(&dst).unwrap(), bytes);
    }
    call("render_deep_stack_contributions", q(3)).unwrap();
    let tagged = fs::read(&dst).unwrap();
    let (i, n) = attr(&tagged, "colorInteropID");
    assert_eq!(&tagged[i..i + n], b"lin_rec709_scene");
    call("render_deep_stack_contributions", q(5)).unwrap(); // untagged, explicit caller responsibility
                                                            // The stricter contribution profile does not change the pre-existing
                                                            // flatten/merge engine contract or extreme-memory parser tests.
    call(
        "flatten_deep_stack",
        json!({"plates":[{"source_path":src,"part_index":1}],"path":d.path("legacy.exr")}),
    )
    .unwrap();
}

fn id_mask_args(src: &Path, dst: &Path, mode: &str, domain: &str, ids: Value) -> Value {
    json!({"source_path":src,"source_part_index":0,"path":dst,"id_channel":if domain=="uint32"{"object.ID"}else{"object.floatBits"},"id_domain":domain,"mode":mode,"ids":ids,"opacity_channel":"A","color_passes":density_passes(),"metadata_keys":["studio.sampleDictionary"]})
}
fn mask_native_args(src: &Path, dst: &Path, metadata: bool) -> Value {
    let mut q = json!({"source_path":src,"path":dst});
    if metadata {
        q["metadata_keys"] = json!(["studio.sampleDictionary", "kimoDeepIdMask"]);
    }
    q
}
fn assert_exact_id_mask(
    original: &(Vec<NativeChannel>, Vec<Vec<Vec<u32>>>),
    edited: &(Vec<NativeChannel>, Vec<Vec<Vec<u32>>>),
    identity: &str,
    ids: &[u32],
    mode: &str,
    channels: &[&str],
) -> (usize, usize) {
    assert_eq!(
        original.0, edited.0,
        "all original native type/name/pLinear declarations must remain exact"
    );
    assert_eq!(original.1.len(), edited.1.len());
    let slot = original.0.iter().position(|c| c.name == identity).unwrap();
    let (mut selected, mut muted) = (0usize, 0usize);
    for (src, dst) in original.1.iter().zip(&edited.1) {
        assert_eq!(src.len(), dst.len());
        for (a, b) in src.iter().zip(dst) {
            let matched = ids.contains(&a[slot]);
            let mute = if mode == "keep" { !matched } else { matched };
            selected += usize::from(matched);
            muted += usize::from(mute);
            for (i, c) in original.0.iter().enumerate() {
                let expected = if mute && channels.contains(&c.name.as_str()) {
                    0
                } else {
                    a[i]
                };
                assert_eq!(
                    b[i], expected,
                    "{} changed unexpectedly for ID {:08x}",
                    c.name, a[slot]
                );
            }
        }
    }
    (selected, muted)
}
#[test]
fn exact_deep_id_optical_keep_remove_preserves_mixed_native_bits_and_reveals_original_samples() {
    let d = Dir::new();
    let src = fixture("id_mattes.exr");
    let source_bytes = fs::read(&src).unwrap();
    let original = d.path("original.exr");
    call("extract_deep_channels",json!({"source_path":src,"source_part_index":0,"path":original,"metadata_keys":["studio.sampleDictionary"]})).unwrap();
    let before = native_scan(&original, 4, 2);
    let output = d.path("mask.exr");
    let scan = d.path("scan.exr");
    let flat = d.path("flat.exr");
    let semantic = ["A", "R", "G", "B", "lighting.R", "lighting.G", "lighting.B"];
    let mut cases = vec![
        ("keep", "uint32", vec![0xffffffff], true),
        (
            "remove",
            "float32_bits",
            vec![0x80000000, 0x7fc01234],
            false,
        ),
        ("remove", "uint32", vec![0x12345678], false),
        ("keep", "uint32", vec![0x12345678], true),
    ];
    for (mode, domain, ids, tiled) in cases.drain(..) {
        let mut q = id_mask_args(
            &src,
            &output,
            mode,
            domain,
            json!(ids.iter().map(|v| format!("0x{v:08x}")).collect::<Vec<_>>()),
        );
        if tiled {
            q["tile_size"] = json!([3, 2]);
        }
        let r = call("mask_deep_ids", q.clone()).unwrap();
        assert_eq!(r["source_samples"], 17);
        assert_eq!(r["output_deep_samples"], 17);
        assert_eq!(r["all_original_channel_types_preserved"], true);
        assert_eq!(r["all_unmuted_native_bits_preserved"], true);
        assert_eq!(r["native_depth_ID_and_auxiliary_bits_preserved"], true);
        assert_eq!(r["sample_order_preserved"], true);
        assert_eq!(r["data_window"], json!([-2, 3, 1, 4]));
        assert_eq!(r["display_window"], json!([-4, 0, 1, 5]));
        let raw = fs::read(&output).unwrap();
        let (i, n) = attr(&raw, "kimoDeepIdMask");
        let manifest: Value = serde_json::from_slice(&raw[i..i + n]).unwrap();
        assert_eq!(manifest["mode"], mode);
        assert_eq!(manifest["id_domain"], domain);
        assert_eq!(manifest["source_part_index"], 0);
        call(
            "extract_deep_channels",
            mask_native_args(&output, &scan, true),
        )
        .unwrap();
        let after = native_scan(&scan, 4, 2);
        let (matched, muted) = assert_exact_id_mask(
            &before,
            &after,
            q["id_channel"].as_str().unwrap(),
            &ids,
            mode,
            &semantic,
        );
        assert_eq!(r["matched_ID_samples"], matched);
        assert_eq!(r["muted_samples"], muted);
        assert_eq!(r["unmuted_samples"], 17 - muted);
        // Kimo's real native flatten explicitly routes the associated RGB
        // pass. This is optical isolation, not the previously visible ID
        // coverage mask: removing other extinction may reveal original data.
        call("flatten_deep_exr",json!({"source_path":output,"path":flat,"source_channels":{"r":"R","g":"G","b":"B","a":"A"}})).unwrap();
        let rgba = pixels(&flat);
        if mode == "keep" && ids[0] == 0xffffffff {
            assert_eq!(rgba[1], [0., 6., 0., 1.]); // formerly coincident opaque tie, now isolated hero
            assert_eq!(rgba[2], [3., -1., 1., 1.]); // formerly behind a partly opaque point
            assert_eq!(rgba[6], [4., 5., 6., 0.]); // existing hidden additive sample now visible
            let orig_flat = d.path("original_flat.exr");
            call("flatten_deep_exr",json!({"source_path":src,"source_part_index":0,"path":orig_flat,"source_channels":{"r":"R","g":"G","b":"B","a":"A"}})).unwrap();
            assert_eq!(pixels(&orig_flat)[6], [1., 2., 3., 1.]); // original opaque front sample occluded the retained emission
                                                                 // The second explicitly associated lighting pass is also muted
                                                                 // by the same native zero edit, not left inconsistent with A.
            call("flatten_deep_exr",json!({"source_path":output,"path":flat,"source_channels":{"r":"lighting.R","g":"lighting.G","b":"lighting.B","a":"A"}})).unwrap();
            assert_eq!(pixels(&flat)[6], [8., 10., 12., 0.]);
        } else if domain == "float32_bits" {
            // -0 and one NaN word selected by exact bits, +0 is a different
            // categorical ID at the same opaque depth and remains intact.
            assert_eq!(rgba[1], [0., 6., 0., 1.]);
        } else if mode == "keep" {
            assert!(rgba.iter().all(|p| *p == [0.; 4]));
            assert_eq!(matched, 0);
            assert_eq!(muted, 17);
        } else {
            assert_eq!(matched, 0);
            assert_eq!(muted, 0);
        }
    }
    assert_eq!(fs::read(&src).unwrap(), source_bytes);
}
#[test]
fn id_mask_half_opacity_only_preserves_native_type_and_depth_holdout() {
    let d = Dir::new();
    let src = fixture("density.exr");
    let original = d.path("original.exr");
    let output = d.path("matte.exr");
    let scan = d.path("scan.exr");
    call("extract_deep_channels",json!({"source_path":src,"source_part_index":1,"path":original,"metadata_keys":["studio.sampleDictionary"]})).unwrap();
    let before = native_scan(&original, 4, 2);
    assert_eq!(before.0.iter().find(|c| c.name == "A").unwrap().kind, 1);
    let r=call("mask_deep_ids",json!({"source_path":src,"source_part_index":1,"path":output,"opacity_channel":"A","role":"holdout","id_channel":"sample.ID","id_domain":"uint32","ids":["0xdeadbeef"],"mode":"remove","tile_size":[3,2],"metadata_keys":["studio.sampleDictionary"]})).unwrap();
    assert_eq!(r["source_samples"], 3);
    assert_eq!(r["matched_ID_samples"], 2);
    assert_eq!(r["muted_samples"], 2);
    call(
        "extract_deep_channels",
        mask_native_args(&output, &scan, true),
    )
    .unwrap();
    let after = native_scan(&scan, 4, 2);
    assert_eq!(
        assert_exact_id_mask(
            &before,
            &after,
            "sample.ID",
            &[0xdeadbeef],
            "remove",
            &["A"]
        ),
        (2, 2)
    );
    assert_eq!(after.0.iter().find(|c| c.name == "A").unwrap().kind, 1);
    assert_eq!(density_value(&after.0, &after.1, 0, 0, "A"), 0.75);
    assert_eq!(density_value(&after.0, &after.1, 2, 0, "A"), 0.);
    assert_eq!(density_value(&after.0, &after.1, 5, 0, "A"), 0.);
}
fn corrupt_first_native_word(
    path: &Path,
    channel: &str,
    word: &[u8],
    w: usize,
    h: usize,
) -> Vec<u8> {
    let (ch, _) = native_scan(path, w, h);
    let mut b = fs::read(path).unwrap();
    let table = attr(&b, "").0;
    let chunk = u64::from_le_bytes(b[table..table + 8].try_into().unwrap()) as usize;
    let total = u32::from_le_bytes(
        b[chunk + 28 + (w - 1) * 4..chunk + 28 + w * 4]
            .try_into()
            .unwrap(),
    ) as usize;
    let mut at = chunk + 28 + w * 4;
    for c in ch {
        if c.name == channel {
            assert_eq!(word.len(), c.size);
            b[at..at + word.len()].copy_from_slice(word);
            return b;
        }
        at += total * c.size;
    }
    panic!("missing native channel {channel}");
}
#[test]
fn deep_id_mask_malformed_associated_values_and_invalid_selection_fail_atomically() {
    let d = Dir::new();
    let src = fixture("id_mattes.exr");
    let output = d.path("master.exr");
    let q = id_mask_args(&src, &output, "remove", "uint32", json!(["0xffffffff"]));
    call("mask_deep_ids", q.clone()).unwrap();
    let good = fs::read(&output).unwrap();
    for (key, value) in [
        ("id_domain", json!("float32_bits")),
        ("id_channel", json!("A")),
        ("id_channel", json!("Z")),
        ("id_channel", json!("utility.half")),
        ("ids", json!([])),
        ("ids", json!([42])),
        ("ids", json!(["0x1"])),
        ("ids", json!(["0xffffffff", "0xFFFFFFFF"])),
        ("mode", json!("guess")),
        ("color_passes", json!([])),
        (
            "color_passes",
            json!([{"r":"lighting.R","g":"lighting.G","b":"lighting.B"}]),
        ), // silently leaving obvious associated base pass forbidden
        ("color_passes", json!([{"r":"R","g":"G","b":"A"}])),
        ("color_passes", json!([{"r":"R","g":"G","b":"Z"}])),
        ("color_passes", json!([{"r":"R","g":"G","b":"B"}])), // ambiguous unlisted lighting pass has no distinct alpha
        ("independent_color_channels", json!(["R"])),
        ("independent_color_channels", json!(["utility.nan"])),
        (
            "independent_color_channels",
            json!(["lighting.R", "lighting.R"]),
        ),
        ("role", json!("holdout")),
        ("tile_size", json!([0, 2])),
        ("metadata_keys", json!(["missing"])),
        ("path", json!(src)),
    ] {
        let mut malformed = q.clone();
        malformed[key] = value;
        assert!(call("mask_deep_ids", malformed).is_err(), "{key}");
        assert_eq!(fs::read(&output).unwrap(), good);
    }
    let mut alias = id_mask_args(
        &src,
        &output,
        "remove",
        "float32_bits",
        json!(["0x7fc01234"]),
    );
    alias["color_passes"] = json!([{"r":"R","g":"G","b":"B"},{"r":"object.floatBits","g":"lighting.G","b":"lighting.B"}]);
    let e = call("mask_deep_ids", alias).unwrap_err();
    assert!(e.contains("identity"), "{e}");
    assert_eq!(fs::read(&output).unwrap(), good);
    // The FIRST original sample is selected for removal. Invalid selected
    // RGB, opacity or depth must still fail closed, not be erased to evade
    // validation. Unselected native utility NaN/Inf bit patterns are valid.
    let original = d.path("original.exr");
    call("extract_deep_channels",json!({"source_path":src,"source_part_index":0,"path":original,"metadata_keys":["studio.sampleDictionary"]})).unwrap();
    let bad = d.path("invalid.exr");
    for (channel, word) in [
        ("R", f32::NAN.to_le_bytes().to_vec()),
        ("lighting.G", 0x7e11u16.to_le_bytes().to_vec()),
        ("A", 1.5f32.to_le_bytes().to_vec()),
        ("Z", (-1f32).to_le_bytes().to_vec()),
    ] {
        fs::write(
            &bad,
            corrupt_first_native_word(&original, channel, &word, 4, 2),
        )
        .unwrap();
        let mut a = q.clone();
        a["source_path"] = json!(bad);
        a["source_part_index"] = json!(0);
        assert!(call("mask_deep_ids", a).is_err(), "{channel}");
        assert_eq!(fs::read(&output).unwrap(), good);
    }
    let mut ss = Session::new();
    ss.resource_limits.max_samples = 16;
    assert!(dispatch(&mut ss, "mask_deep_ids", &q).is_err());
    assert_eq!(fs::read(&output).unwrap(), good);
    let mut ss = Session::new();
    ss.resource_limits.memory_bytes = 8 << 20;
    assert!(dispatch(&mut ss, "mask_deep_ids", &q).is_err());
    assert_eq!(fs::read(&output).unwrap(), good);
}

#[test]
fn id_mask_protects_ambiguous_rgb_utility_and_separate_alpha_native_words() {
    let d = Dir::new();
    let src = fixture("id_mask_independent.exr");
    let output = d.path("independent.exr");
    let original = d.path("original.exr");
    call(
        "extract_deep_channels",
        json!({"source_path":src,"path":original,"metadata_keys":["studio.sampleDictionary"]}),
    )
    .unwrap();
    let before = native_scan(&original, 4, 2);
    std::fs::write(&output, b"previous master").unwrap();
    let mut q = id_mask_args(&src, &output, "remove", "uint32", json!(["0xffffffff"]));
    let e = call("mask_deep_ids", q.clone()).unwrap_err();
    assert!(e.contains("undeclared RGB pass"), "{e}");
    assert_eq!(fs::read(&output).unwrap(), b"previous master");
    q["independent_color_channels"] = json!(["normal.R", "normal.G", "normal.B"]);
    let r = call("mask_deep_ids", q.clone()).unwrap();
    assert_eq!(
        r["independent_color_channels"],
        json!(["normal.B", "normal.G", "normal.R"])
    );
    let after = native_scan(&output, 4, 2);
    let (matched, muted) = assert_exact_id_mask(
        &before,
        &after,
        "object.ID",
        &[0xffffffff],
        "remove",
        &["A", "R", "G", "B", "lighting.R", "lighting.G", "lighting.B"],
    );
    assert_eq!(r["matched_ID_samples"], matched);
    assert_eq!(r["muted_samples"], muted);
    assert!(muted > 0);
    // All auxiliary radiance/alpha have their own associated source; normal
    // signed vectors are declared independent, both kept exactly including
    // original HALF negative-zero bits, even where the primary is muted.
    let n = after.0.iter().position(|c| c.name == "normal.G").unwrap();
    assert_eq!(after.1[0][0][n], 0x8000);
    let a = after.0.iter().position(|c| c.name == "aux.A").unwrap();
    assert_eq!(after.1[0][0][a], 0.25f32.to_bits());
}

#[test]
fn id_mask_sibling_alpha_cannot_infer_independence_if_repurposed_as_identity_or_radiance() {
    let d = Dir::new();
    let src = fixture("id_mask_independent.exr");
    let original = d.path("original.exr");
    let output = d.path("output.exr");
    call(
        "extract_deep_channels",
        json!({"source_path":src,"path":original}),
    )
    .unwrap();
    let before = native_scan(&original, 4, 2);
    let mut q = id_mask_args(
        &src,
        &output,
        "remove",
        "float32_bits",
        json!(["0x3e800000"]),
    );
    q["id_channel"] = json!("aux.A");
    q["independent_color_channels"] = json!(["normal.R", "normal.G", "normal.B"]);
    fs::write(&output, b"previous master").unwrap();
    // SDK source aux.A is precisely FLOAT 0x3e800000 on every original
    // sample. Explicitly declaring those bits a categorical ID means it can
    // no longer infer independent opacity for the RGB-looking aux channels.
    let error = call("mask_deep_ids", q.clone()).unwrap_err();
    assert!(error.contains("undeclared RGB pass"), "{error}");
    assert_eq!(fs::read(&output).unwrap(), b"previous master");
    // Explicit acknowledgement of the unrelated RGB-looking utility words
    // makes the same exact bit-domain selection unambiguous; each original
    // sample is muted but all aux and normal words remain untouched.
    q["independent_color_channels"] =
        json!(["normal.R", "normal.G", "normal.B", "aux.R", "aux.G", "aux.B"]);
    let r = call("mask_deep_ids", q).unwrap();
    assert_eq!(r["matched_ID_samples"], 17);
    let after = native_scan(&output, 4, 2);
    assert_eq!(
        assert_exact_id_mask(
            &before,
            &after,
            "aux.A",
            &[0x3e800000],
            "remove",
            &["A", "R", "G", "B", "lighting.R", "lighting.G", "lighting.B"]
        ),
        (17, 17)
    );
    // Repurposing aux.A as a selected associated RGB component likewise
    // means it is no longer distinct unedited opacity. One of its original
    // RGB-looking siblings is still unedited and ambiguous, so fail closed.
    let mut q = id_mask_args(&src, &output, "remove", "uint32", json!(["0xffffffff"]));
    q["independent_color_channels"] = json!(["normal.R", "normal.G", "normal.B"]);
    q["color_passes"] = json!([{"r":"R","g":"G","b":"B"},{"r":"lighting.R","g":"lighting.G","b":"lighting.B"},{"r":"aux.R","g":"aux.G","b":"aux.A"}]);
    let good = fs::read(&output).unwrap();
    let e = call("mask_deep_ids", q).unwrap_err();
    assert!(e.contains("undeclared RGB pass"), "{e}");
    assert_eq!(fs::read(&output).unwrap(), good);
}

const ZIPS_META: &str = "studio.sampleDictionary";
fn raw_zips_request(src: &Path, part: usize, path: &Path) -> Value {
    json!({"source_path":src,"source_part_index":part,"path":path,"metadata_keys":[ZIPS_META],"preserve_color_metadata":true})
}
fn zips_output_fixture(dst: &Path) {
    let src = fixture("zips_output.exr");
    let before = fs::read(&src).unwrap();
    for (name, part, compression, tiled, select_ids) in [
        ("scan_none", 0, "none", false, false),
        ("scan_zips", 0, "zips", false, false),
        ("tile_zips", 1, "zips", true, false),
        ("tile_ids", 0, "zips", true, true),
    ] {
        let out = dst.join(format!("{name}.exr"));
        let mut r = raw_zips_request(&src, part, &out);
        r["compression"] = json!(compression);
        if tiled {
            r["tile_size"] = json!([32, 2]);
        }
        if select_ids {
            r["channels"] = json!(["object.ID"]);
        }
        let report = call("extract_deep_channels", r.clone()).unwrap();
        assert_eq!(report["compression"], compression);
        assert_eq!(report["output_deep_samples"], 1025);
        let bytes = fs::read(&out).unwrap();
        assert_eq!(
            bytes[attr(&bytes, "compression").0],
            if compression == "zips" { 2 } else { 0 }
        );
        // No RNG, timestamp, or parallel chunk completion order in the writer.
        call("extract_deep_channels", r).unwrap();
        assert_eq!(fs::read(&out).unwrap(), bytes);
    }
    assert_eq!(fs::read(&src).unwrap(), before);
}
#[test]
fn native_deep_zips_mixed_compressed_raw_empty_and_edge_counts_are_lossless() {
    let d = Dir::new();
    zips_output_fixture(&d.0);
    let none = d.path("scan_none.exr");
    let scan = d.path("scan_zips.exr");
    let tile = d.path("tile_zips.exr");
    let ids = d.path("tile_ids.exr");
    let norm = d.path("normalized.exr");
    let original = fs::read(&none).unwrap();
    assert!(fs::metadata(&scan).unwrap().len() < original.len() as u64);
    for p in [&scan, &tile] {
        call("extract_deep_channels", raw_zips_request(p, 0, &norm)).unwrap();
        assert_eq!(fs::read(&norm).unwrap(), original);
        assert_eq!(native_scan(&norm, 65, 5), native_scan(&none, 65, 5));
    }
    let mut expected = raw_zips_request(&none, 0, &norm);
    expected["channels"] = json!(["object.ID"]);
    call("extract_deep_channels", expected).unwrap();
    let exact = fs::read(&norm).unwrap();
    call("extract_deep_channels", raw_zips_request(&ids, 0, &norm)).unwrap();
    assert_eq!(fs::read(&norm).unwrap(), exact);
    let (ch, px) = native_scan(&norm, 65, 5);
    assert_eq!(ch.len(), 1);
    assert_eq!(ch[0].name, "object.ID");
    assert_eq!(px[0], vec![vec![0xdeadbeef]; 4]);
    assert_eq!(px[4 * 65 + 64], vec![vec![0xffffffff]]);
    // Read real tile chunk headers, not just EXR compression metadata.
    // Count cumulative tables must use clipped raw byte length for ZIPS.
    let bytes = fs::read(&ids).unwrap();
    let table = attr(&bytes, "").0;
    let u64at = |i| u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap()) as usize;
    let mut forms = [0; 5]; // compressed counts, raw counts, packed samples, raw samples, empty samples
    let mut corrupted = None;
    for i in 0..9 {
        let off = u64at(table + i * 8);
        let cw = (65 - i % 3 * 32).min(32);
        let ch = (5 - i / 3 * 2).min(2);
        let count = u64at(off + 16);
        let packed = u64at(off + 24);
        let raw = u64at(off + 32);
        assert!(count > 0 && count <= cw * ch * 4 && packed <= raw);
        forms[usize::from(count == cw * ch * 4)] += 1;
        let slot = if raw == 0 {
            4
        } else if packed == raw {
            3
        } else {
            2
        };
        forms[slot] += 1;
        if slot == 2 && corrupted.is_none() {
            let mut bad = bytes.clone();
            // Corrupt the final byte in the actual zlib checksum, preserving
            // all legal header counts, sizes and offset-table locations.
            bad[off + 40 + count + packed - 1] ^= 0x80;
            corrupted = Some(bad);
        }
    }
    assert!(forms.iter().all(|n| *n > 0), "mixed block modes {forms:?}");
    let bad = d.path("bad_checksum.exr");
    fs::write(&bad, corrupted.unwrap()).unwrap();
    fs::write(&norm, b"previous master").unwrap();
    assert!(call("extract_deep_channels", raw_zips_request(&bad, 0, &norm)).is_err());
    assert_eq!(fs::read(&norm).unwrap(), b"previous master");
    // Explicit invalid codec is never silently treated as NONE or a flat ZIP.
    for value in [json!("zip"), json!("dwaa"), json!(2)] {
        let mut r = raw_zips_request(&none, 0, &norm);
        r["compression"] = value;
        assert!(call("extract_deep_channels", r).is_err());
        assert_eq!(fs::read(&norm).unwrap(), b"previous master");
    }
}

// Every operation with a native deep output uses the same block codec, and
// plain/packed transport must not alter any computed or original native bits.
// Normalization to NONE permits exact raw-byte equality rather than a fuzzy
// numerical comparison (the independent SDK additionally checks the codec).
fn compare_zips_transport(op: &str, args: Value, d: &Dir) {
    let none = d.path("none.exr");
    let zip = d.path("zips.exr");
    let a = d.path("normalized-none.exr");
    let b = d.path("normalized-zips.exr");
    for tiled in [false, true] {
        let mut request = args.clone();
        request["path"] = json!(none);
        if tiled {
            request["tile_size"] = json!([3, 2]);
        }
        let report = call(op, request.clone()).unwrap();
        assert_eq!(report["compression"], "none", "{op}");
        request["path"] = json!(zip);
        request["compression"] = json!("zips");
        let report = call(op, request).unwrap();
        assert_eq!(report["compression"], "zips", "{op}");
        let zip_bytes = fs::read(&zip).unwrap();
        assert_eq!(zip_bytes[attr(&zip_bytes, "compression").0], 2, "{op}");
        let meta = if op == "mask_deep_ids" {
            json!([ZIPS_META, "kimoDeepIdMask"])
        } else if matches!(op, "annotate_deep_visibility" | "join_deep_channels") {
            json!([ZIPS_META])
        } else {
            json!([])
        };
        for (src, dst) in [(&none, &a), (&zip, &b)] {
            call(
                "extract_deep_channels",
                json!({"source_path":src,"path":dst,"metadata_keys":meta}),
            )
            .unwrap();
        }
        assert_eq!(
            fs::read(&a).unwrap(),
            fs::read(&b).unwrap(),
            "{op}, tile={tiled}"
        );
    }
}
#[test]
fn every_deep_writer_supports_zips_without_changing_sample_values() {
    let d = Dir::new();
    let beauty = fixture("beauty.exr");
    let matte = fixture("matte.exr");
    let density = fixture("density.exr");
    let join = fixture("join_plates.exr");
    let dst = d.path("ignored.exr");
    for (op, args) in [
        (
            "merge_deep_exr",
            json!({"source_path":beauty,"other_path":matte}),
        ),
        (
            "merge_deep_stack",
            json!({"plates":[{"source_path":beauty},{"source_path":matte}]}),
        ),
        (
            "subset_deep_exr",
            json!({"source_path":beauty,"depth_range":[1.,2.5]}),
        ),
        (
            "subset_deep_exr",
            json!({"source_path":density,"source_part_index":1,"role":"holdout","source_channels":{"a":"A"},"depth_range":[1.,3.]}),
        ),
        (
            "convert_deep_color",
            json!({"source_path":fixture("color_deep.exr"),"from_space":"lin_rec709_scene","to_space":"lin_ap1_scene"}),
        ),
        (
            "join_deep_channels",
            json!({"inputs":[join_part(&join,0),join_part(&join,1)],"anchors":JOIN_ANCHORS,"allow_reorder":true,"metadata_keys":[ZIPS_META]}),
        ),
        (
            "remap_deep_density",
            json!({"source_path":density,"source_part_index":0,"opacity_channel":"A","color_passes":density_passes(),"density_scale":0.5}),
        ),
        ("annotate_deep_visibility", visibility_args(&density, &dst)),
        (
            "mask_deep_ids",
            id_mask_args(
                &fixture("id_mattes.exr"),
                &dst,
                "remove",
                "uint32",
                json!(["0xffffffff"]),
            ),
        ),
    ] {
        compare_zips_transport(op, args, &d);
    }
    // Explicit ZIPS is scoped to native deep outputs; no implicit change to
    // the ordinary flat output profiles or their existing uncompressed data.
    let path = d.path("flat.exr");
    fs::write(&path, b"previous").unwrap();
    assert!(call(
        "flatten_deep_exr",
        json!({"source_path":beauty,"compression":"zips","path":path})
    )
    .is_err());
    assert!(call(
        "flatten_deep_stack",
        json!({"plates":[{"source_path":beauty}],"compression":"zips","path":path})
    )
    .is_err());
    assert_eq!(fs::read(&path).unwrap(), b"previous");
}

fn assemble_main_args(path: &Path) -> Value {
    let raw = fixture("raw_channels.exr");
    let other = fixture("assemble_parts.exr");
    json!({"parts":[
        {"name":"data.zips","source_path":raw,"part_index":0,"metadata_keys":["studio.sample.dictionary.long.attribute","studio.sampleScale"]},
        {"name":"surface beauty","source_path":other,"part_index":1,"metadata_keys":["studio.sampleDictionary"]},
        {"name":"data.rle","source_path":raw,"part_index":1,"metadata_keys":["studio.sample.dictionary.long.attribute"]},
        {"name":"volume beauty","source_path":other,"part_index":2,"metadata_keys":["studio.sampleDictionary"]}
    ],"path":path})
}
fn assemble_inherit_args(path: &Path) -> Value {
    json!({"parts":[{"name":"raw data","source_path":fixture("raw_channels.exr"),"part_index":2,"metadata_keys":["studio.sample.dictionary.long.attribute"]},
        {"name":"linear beauty","source_path":fixture("assemble_optional.exr"),"metadata_keys":["studio.sampleDictionary"]}],"path":path,"inherit_missing_shared_metadata":true})
}
fn part_header_value<'a>(bytes: &'a [u8], part: usize, key: &str) -> Option<&'a [u8]> {
    let mut i = 8;
    for id in 0..=part {
        while bytes[i] != 0 {
            let n = bytes[i..].iter().position(|v| *v == 0).unwrap();
            let name = &bytes[i..i + n];
            i += n + 1;
            i += bytes[i..].iter().position(|v| *v == 0).unwrap() + 1;
            let len = u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
            i += 4;
            if id == part && name == key.as_bytes() {
                return Some(&bytes[i..i + len]);
            }
            i += len;
        }
        i += 1;
    }
    None
}
fn packed_deep_part_bytes(bytes: &[u8], part: usize) -> Vec<Vec<u8>> {
    let flags = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    let multi = flags & 0x1000 != 0;
    let (counts, table) = if multi {
        multipart_tables(bytes)
    } else {
        (
            vec![u32::from_le_bytes(
                part_header_value(bytes, 0, "chunkCount")
                    .unwrap()
                    .try_into()
                    .unwrap(),
            ) as usize],
            attr(bytes, "").0,
        )
    };
    let tile = part_header_value(bytes, part, "type").unwrap() == b"deeptile";
    let coord = if tile { 16 } else { 4 };
    let prefix = usize::from(multi) * 4;
    let start: usize = counts[..part].iter().sum();
    let u64at = |i| u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap()) as usize;
    (start..start + counts[part])
        .map(|i| {
            let offset = u64at(table + i * 8);
            if multi {
                assert_eq!(
                    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()),
                    part as u32
                );
            }
            let at = offset + prefix;
            let count_size = u64at(at + coord);
            let data_size = u64at(at + coord + 8);
            bytes[at..at + coord + 24 + count_size + data_size].to_vec()
        })
        .collect()
}
fn assert_assembled_parts(args: &Value, path: &Path) {
    let bytes = fs::read(path).unwrap();
    let flags = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    assert_eq!(flags & 0x1800, 0x1800);
    let (counts, table) = multipart_tables(&bytes);
    assert_eq!(counts.len(), args["parts"].as_array().unwrap().len());
    let offsets: Vec<_> = (0..counts.iter().sum::<usize>())
        .map(|i| u64::from_le_bytes(bytes[table + i * 8..table + i * 8 + 8].try_into().unwrap()))
        .collect();
    assert!(offsets.windows(2).all(|p| p[0] < p[1]));
    for (i, p) in args["parts"].as_array().unwrap().iter().enumerate() {
        let src = fs::read(p["source_path"].as_str().unwrap()).unwrap();
        let part = p["part_index"].as_u64().unwrap_or(0) as usize;
        assert_eq!(
            part_header_value(&bytes, i, "name"),
            Some(p["name"].as_str().unwrap().as_bytes())
        );
        assert_eq!(part_header_value(&bytes, i, "lineOrder"), Some(&[0u8][..]));
        for key in [
            "channels",
            "dataWindow",
            "displayWindow",
            "pixelAspectRatio",
            "screenWindowWidth",
            "screenWindowCenter",
            "compression",
            "type",
            "version",
            "chunkCount",
            "tiles",
            "worldToCamera",
            "worldToNDC",
            "colorInteropID",
            "view",
        ] {
            assert_eq!(
                part_header_value(&bytes, i, key),
                part_header_value(&src, part, key),
                "part {i} {key}"
            );
        }
        for key in p["metadata_keys"].as_array().unwrap() {
            let k = key.as_str().unwrap();
            assert_eq!(
                part_header_value(&bytes, i, k),
                part_header_value(&src, part, k)
            );
        }
        assert_eq!(
            packed_deep_part_bytes(&bytes, i),
            packed_deep_part_bytes(&src, part),
            "native original packed chunk payloads changed in part {i}"
        );
    }
}
fn assemble_proof_fixture(dir: &Path) {
    for (name, args) in [
        ("assembled", assemble_main_args(&dir.join("assembled.exr"))),
        (
            "inherited",
            assemble_inherit_args(&dir.join("inherited.exr")),
        ),
    ] {
        let path = dir.join(format!("{name}.exr"));
        call("assemble_deep_parts", args.clone()).unwrap();
        assert_assembled_parts(&args, &path);
        let bytes = fs::read(&path).unwrap();
        call("assemble_deep_parts", args).unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}
#[test]
fn assemble_native_multipart_preserves_original_packed_blocks_types_windows_and_codecs() {
    let d = Dir::new();
    let out = d.path("assembled.exr");
    let args = assemble_main_args(&out);
    let source_a = fs::read(fixture("raw_channels.exr")).unwrap();
    let source_b = fs::read(fixture("assemble_parts.exr")).unwrap();
    let report = call("assemble_deep_parts", args.clone()).unwrap();
    assert_eq!(report["format"], "multipart_deep_exr");
    assert_eq!(report["part_count"], 4);
    assert_eq!(report["input_samples"], 68);
    assert_eq!(report["recompression_applied"], false);
    assert_eq!(report["original_packed_payload_bytes_preserved"], true);
    assert_eq!(report["physical_chunk_order"], "increasing_y");
    assert_eq!(report["parts"][0]["compression"], "zips");
    assert_eq!(report["parts"][1]["compression"], "none");
    assert_eq!(report["parts"][2]["compression"], "rle");
    assert_eq!(report["parts"][3]["storage"], "deeptile");
    assert_eq!(report["parts"][1]["data_window"], json!([3, 1, 7, 3]));
    assert_assembled_parts(&args, &out);
    let bytes = fs::read(&out).unwrap();
    // Input source selected parts actually have different original physical
    // chunk order and independent camera metadata. Preserve camera per part;
    // packaging asserts only the standard shared header fields, not optical
    // registration between all the selected original content.
    assert_ne!(
        part_header_value(&bytes, 0, "worldToCamera"),
        part_header_value(&bytes, 1, "worldToCamera")
    );
    assert_eq!(
        part_header_value(&source_b, 1, "lineOrder"),
        Some(&[1u8][..])
    );
    assert_eq!(part_header_value(&bytes, 1, "lineOrder"), Some(&[0u8][..]));
    assert!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()) & 0x400 != 0); // original long native names
    for (i, p) in args["parts"].as_array().unwrap().iter().enumerate() {
        let a = d.path("original-normalized.exr");
        let b = d.path("output-normalized.exr");
        let keys = &p["metadata_keys"];
        call("extract_deep_channels",json!({"source_path":p["source_path"],"source_part_index":p["part_index"],"path":a,"metadata_keys":keys})).unwrap();
        call(
            "extract_deep_channels",
            json!({"source_path":out,"source_part_index":i,"path":b,"metadata_keys":keys}),
        )
        .unwrap();
        assert_eq!(
            fs::read(&a).unwrap(),
            fs::read(&b).unwrap(),
            "native exact part {i}"
        );
    }
    call("assemble_deep_parts", args).unwrap();
    assert_eq!(fs::read(&out).unwrap(), bytes);
    assert_eq!(fs::read(fixture("raw_channels.exr")).unwrap(), source_a);
    assert_eq!(fs::read(fixture("assemble_parts.exr")).unwrap(), source_b);
}
#[test]
fn assemble_shared_optional_tags_require_explicit_inheritance_and_never_conflict() {
    let d = Dir::new();
    let out = d.path("inherited.exr");
    let args = assemble_inherit_args(&out);
    let mut strict = args.clone();
    strict["inherit_missing_shared_metadata"] = json!(false);
    fs::write(&out, b"previous master").unwrap();
    let e = call("assemble_deep_parts", strict).unwrap_err();
    assert!(e.contains("shared optional metadata is missing"), "{e}");
    assert_eq!(fs::read(&out).unwrap(), b"previous master");
    let r = call("assemble_deep_parts", args.clone()).unwrap();
    assert_eq!(r["input_samples"], 24);
    assert_eq!(
        r["parts"][0]["inherited_shared_metadata"],
        json!(["chromaticities"])
    );
    assert_eq!(
        r["parts"][1]["inherited_shared_metadata"],
        json!(["timeCode"])
    );
    assert_assembled_parts(&args, &out);
    let good = fs::read(&out).unwrap();
    assert_eq!(
        part_header_value(&good, 0, "timeCode"),
        part_header_value(&good, 1, "timeCode")
    );
    assert_eq!(
        part_header_value(&good, 0, "chromaticities"),
        part_header_value(&good, 1, "chromaticities")
    );
    assert_eq!(
        part_header_value(&good, 0, "colorInteropID"),
        Some(b"data".as_slice())
    );
    // Explicit inheritance may fill an absent file-wide label, never erase a
    // contradictory known frame label or different physical display/aspect.
    let mut conflict = args.clone();
    conflict["parts"][1]["source_path"] = json!(fixture("assemble_conflict.exr"));
    let e = call("assemble_deep_parts", conflict).unwrap_err();
    assert!(
        e.contains("shared chromaticities or timeCode conflict"),
        "{e}"
    );
    let mut conflict = args.clone();
    conflict["parts"][1]["source_path"] = json!(fixture("beauty.exr"));
    conflict["parts"][1]["metadata_keys"] = json!([]);
    let e = call("assemble_deep_parts", conflict).unwrap_err();
    assert!(e.contains("display window or pixel aspect"), "{e}");
    let mut raw = fs::read(fixture("assemble_optional.exr")).unwrap();
    let a = attr(&raw, "pixelAspectRatio").0;
    raw[a..a + 4].copy_from_slice(&2f32.to_le_bytes());
    let bad = d.path("aspect.exr");
    fs::write(&bad, raw).unwrap();
    let mut conflict = args;
    conflict["parts"][1]["source_path"] = json!(bad);
    let e = call("assemble_deep_parts", conflict).unwrap_err();
    assert!(e.contains("display window or pixel aspect"), "{e}");
    assert_eq!(fs::read(&out).unwrap(), good);
}
#[test]
fn assemble_selected_corrupt_payload_duplicate_selection_and_limits_fail_atomically() {
    let d = Dir::new();
    let out = d.path("master.exr");
    let args = assemble_main_args(&out);
    fs::write(&out, b"prior").unwrap();
    for (key, value) in [
        ("name", json!("data.zips")),
        ("part_index", json!(0)),
        ("metadata_keys", json!(["channels"])),
    ] {
        let mut invalid = args.clone();
        invalid["parts"][1][key] = value;
        assert!(call("assemble_deep_parts", invalid).is_err(), "{key}");
        assert_eq!(fs::read(&out).unwrap(), b"prior");
    }
    let mut missing = args.clone();
    missing["parts"][0]
        .as_object_mut()
        .unwrap()
        .remove("part_index");
    assert!(call("assemble_deep_parts", missing).is_err());
    let mut duplicate = args.clone();
    duplicate["parts"][2]["part_index"] = json!(0);
    let e = call("assemble_deep_parts", duplicate).unwrap_err();
    assert!(e.contains("duplicate selected source part"), "{e}");
    let mut same = args.clone();
    same["path"] = args["parts"][0]["source_path"].clone();
    assert!(call("assemble_deep_parts", same).is_err());
    // Corrupt actual SDK ZIPS sample checksum, not declared chunk size: all
    // original headers/chunk addresses still parse, but the same-read packed
    // byte validation must refuse publishing a malformed selected part.
    let mut raw = fs::read(fixture("raw_channels.exr")).unwrap();
    let (_, table) = multipart_tables(&raw);
    let off = u64::from_le_bytes(raw[table..table + 8].try_into().unwrap()) as usize;
    let cn = u64::from_le_bytes(raw[off + 20..off + 28].try_into().unwrap()) as usize;
    let pn = u64::from_le_bytes(raw[off + 28..off + 36].try_into().unwrap()) as usize;
    let rn = u64::from_le_bytes(raw[off + 36..off + 44].try_into().unwrap()) as usize;
    assert!(pn < rn);
    raw[off + 44 + cn + pn - 1] ^= 0x80;
    let bad = d.path("bad-zips.exr");
    fs::write(&bad, raw).unwrap();
    let mut corrupt = args.clone();
    corrupt["parts"][0]["source_path"] = json!(bad);
    assert!(call("assemble_deep_parts", corrupt).is_err());
    assert_eq!(fs::read(&out).unwrap(), b"prior");
    // Input path/metadata/chunk bounds for unselected siblings are validated,
    // but unselected sample bytes intentionally are NOT decoded or copied.
    let mut unselected = args.clone();
    unselected["parts"][2]["source_path"] = json!(bad);
    let r = call("assemble_deep_parts", unselected).unwrap();
    assert_eq!(r["input_samples"], 68);
    let good = fs::read(&out).unwrap();
    let mut raw = fs::read(fixture("assemble_parts.exr")).unwrap();
    let (counts, table) = multipart_tables(&raw);
    let off = u64::from_le_bytes(
        raw[table + counts[0] * 8..table + counts[0] * 8 + 8]
            .try_into()
            .unwrap(),
    ) as usize;
    // Multipart scanline prefix+row+three u64 sizes, then raw count table.
    raw[off + 32..off + 36].copy_from_slice(&u32::MAX.to_le_bytes());
    let bad = d.path("bad-count.exr");
    fs::write(&bad, raw).unwrap();
    let mut corrupt = args.clone();
    corrupt["parts"][1]["source_path"] = json!(bad);
    assert!(call("assemble_deep_parts", corrupt).is_err());
    assert_eq!(fs::read(&out).unwrap(), good);
    let mut ss = Session::new();
    ss.resource_limits.max_samples = 40;
    let e = dispatch(&mut ss, "assemble_deep_parts", &args).unwrap_err();
    assert!(e.contains("aggregate multipart"), "{e}");
    assert_eq!(fs::read(&out).unwrap(), good);
    let mut ss = Session::new();
    ss.resource_limits.memory_bytes = 16 << 20;
    assert!(dispatch(&mut ss, "assemble_deep_parts", &args).is_err());
    assert_eq!(fs::read(&out).unwrap(), good);
}

#[test]
fn paired_uint64_deep_ids_match_both_words_for_mattes_and_optical_cuts() {
    let d = Dir::new();
    let src = fixture("id_64_pair.exr");
    let saved = fs::read(&src).unwrap();
    let hero = "0x80000001ffffffff";
    let prop = "0x80000002ffffffff"; // same low word
    let edge = "0x80000001fffffffe"; // same value as hero if coerced to f64
    let dst = d.path("selection.exr");
    let flat = d.path("flat.exr");
    let route = json!({"source_path":src,"path":dst,"opacity_channel":"A","id_domain":"uint64_pair","id_channel":"id.low","id_high_channel":"id.high"});
    let mut q = route.clone();
    q["groups"] = json!([{"channel":"hero","ids":[hero]},{"channel":"prop","ids":[prop]},{"channel":"edge","ids":[edge]}]);
    let result = call("render_deep_id_mattes", q).unwrap();
    assert_eq!(result["id_high_channel"], "id.high");
    let maps = scalar_masks(&dst, 3, 1, 0);
    assert_eq!(maps["hero"], vec![0.5, 0., 0.]);
    assert_eq!(maps["prop"], vec![0.5, 0., 0.]);
    assert_eq!(maps["edge"], vec![0., 1., 0.]);

    let (original_channels, original) = native_scan(&src, 3, 1);
    let hi = original_channels
        .iter()
        .position(|c| c.name == "id.high")
        .unwrap();
    let lo = original_channels
        .iter()
        .position(|c| c.name == "id.low")
        .unwrap();
    for (mode, expected) in [
        ("keep", [[0.5, 0., 0., 0.5], [1., 0., 0., 1.], [0.; 4]]),
        ("remove", [[0., 1., 0., 1.], [0., 0., 1., 1.], [0.; 4]]),
    ] {
        let mut q = route.clone();
        q["ids"] = json!([hero]);
        q["mode"] = json!(mode);
        q["color_passes"] = json!([{"r":"R","g":"G","b":"B"}]);
        let r = call("mask_deep_ids", q).unwrap();
        assert_eq!(r["matched_ID_samples"], 2);
        assert_eq!(r["id_high_channel"], "id.high");
        let (cs, ps) = native_scan(&dst, 3, 1);
        assert_eq!(cs, original_channels);
        assert_eq!(ps.len(), original.len());
        for (a, b) in original.iter().zip(ps) {
            assert_eq!(a.len(), b.len());
            for (s, t) in a.iter().zip(b) {
                let muted = ((u64::from(s[hi]) << 32 | u64::from(s[lo])) == 0x8000_0001_ffff_ffff)
                    == (mode == "remove");
                for (i, c) in cs.iter().enumerate() {
                    assert_eq!(
                        t[i],
                        if muted && matches!(c.name.as_str(), "R" | "G" | "B" | "A") {
                            0
                        } else {
                            s[i]
                        }
                    );
                }
            }
        }
        call("flatten_deep_exr", json!({"source_path":dst,"path":flat,"source_channels":{"r":"R","g":"G","b":"B","a":"A"}})).unwrap();
        assert_eq!(pixels(&flat), expected);
    }
    assert_eq!(fs::read(src).unwrap(), saved);
}

#[test]
fn paired_uint64_deep_ids_reject_ambiguous_routes_and_widths_transactionally() {
    let d = Dir::new();
    let src = fixture("id_64_pair.exr");
    let dst = d.path("previous.exr");
    fs::write(&dst, b"previous master").unwrap();
    for op in ["mask_deep_ids", "render_deep_id_mattes"] {
        for (domain, high, word) in [
            ("uint64_pair", None, "0x80000001ffffffff"),
            ("uint64_pair", Some("id.low"), "0x80000001ffffffff"),
            ("uint64_pair", Some("R"), "0x80000001ffffffff"),
            ("uint64_pair", Some("Z"), "0x80000001ffffffff"),
            ("uint64_pair", Some("missing"), "0x80000001ffffffff"),
            ("uint64_pair", Some("id.high"), "0xffffffff"),
            ("uint64_pair", Some("id.high"), "0x80000001fffffffz"),
            ("uint32", Some("id.high"), "0xffffffff"),
            ("uint32", None, "0x80000001ffffffff"),
        ] {
            let mut q = json!({"source_path":src,"path":dst,"opacity_channel":"A","id_domain":domain,"id_channel":"id.low"});
            if let Some(name) = high {
                q["id_high_channel"] = json!(name);
            }
            if op == "mask_deep_ids" {
                q["ids"] = json!([word]);
                q["mode"] = json!("keep");
                q["color_passes"] = json!([{"r":"R","g":"G","b":"B"}]);
            } else {
                q["groups"] = json!([{"channel":"selected","ids":[word]}]);
            }
            assert!(call(op, q).is_err(), "{op} {domain} {high:?} {word}");
            assert_eq!(fs::read(&dst).unwrap(), b"previous master");
        }
    }
}

#[test]
fn sdk_standard_deep_id_manifest_resolves_raw_ids_and_component_names_exactly() {
    let src = fixture("id_manifest.exr");
    let original = fs::read(&src).unwrap();
    let mut q = json!({"source_path":src,"id_channel":"objectid0","id_high_channel":"objectid1","limit":128});
    let first = call("resolve_deep_ids", q.clone()).unwrap();
    assert_eq!(first["group_entry_count"], 141);
    assert_eq!(first["lifetime"], "shot");
    assert_eq!(first["id_delta_storage"], "variable");
    assert_eq!(first["pixel_data_examined"], false);
    assert_eq!(first["next_after_id"], "0x000000000000007f");
    q["after_id"] = first["next_after_id"].clone();
    let tail = call("resolve_deep_ids", q.clone()).unwrap();
    assert_eq!(tail["entries"].as_array().unwrap().len(), 13);
    assert!(tail["next_after_id"].is_null());
    q.as_object_mut().unwrap().remove("after_id");
    q["match_components"] = json!({"asset":"hero","material":"red"});
    let hero = call("resolve_deep_ids", q.clone()).unwrap();
    assert_eq!(hero["matched_count"], 1);
    assert_eq!(hero["entries"][0]["id"], "0x80000001ffffffff");
    q["ids"] = json!(["0x80000002ffffffff"]);
    assert_eq!(
        call("resolve_deep_ids", q.clone()).unwrap()["matched_count"],
        0
    );
    q["match_components"] = json!({});
    assert_eq!(
        call("resolve_deep_ids", q).unwrap()["entries"][0]["components"]["asset"],
        "prop"
    );

    let mat = call(
        "resolve_deep_ids",
        json!({"source_path":src,"id_channel":"materialid"}),
    )
    .unwrap();
    assert_eq!(
        mat["entries"][1],
        json!({"id":"0xf0000000","components":{"material":"wood"}})
    );
    let particles = call(
        "resolve_deep_ids",
        json!({"source_path":src,"id_channel":"particleid0","id_high_channel":"particleid1"}),
    )
    .unwrap();
    assert_eq!(particles["entries"][1]["id"], "0xf000000000000000");
    assert_eq!(particles["lifetime"], "stable");
    assert_eq!(particles["id_delta_storage"], "fixed64");
    assert_eq!(mat["id_delta_storage"], "fixed32");
    assert_eq!(fs::read(src).unwrap(), original);
}

#[test]
fn standard_deep_manifest_header_only_query_rejects_wrong_types_groups_and_filters() {
    let d = Dir::new();
    let src = fixture("id_manifest.exr");
    let mut original = fs::read(&src).unwrap();
    let q = json!({"source_path":src,"id_channel":"objectid0","id_high_channel":"objectid1"});
    for (key, value) in [
        ("id_high_channel", json!("objectid0")),
        ("id_high_channel", json!("particleid1")),
        ("id_high_channel", Value::Null),
        ("id_channel", json!("R")),
        ("source_part_index", json!(2)),
        ("match_components", json!({"missing":"x"})),
        ("ids", json!([])),
        ("ids", json!(["0xffffffff"])),
        ("ids", json!(["0x80000001ffffffff", "0x80000001FFFFFFFF"])),
        ("after_id", json!("0")),
        ("limit", json!(0)),
        ("limit", json!(129)),
    ] {
        let mut bad = q.clone();
        bad[key] = value;
        assert!(call("resolve_deep_ids", bad).is_err(), "{key}");
    }
    // The operation is explicitly a *header* reader. Altering payload bytes
    // should never purport to validate the pixel samples, or read them here.
    let path = d.path("header.exr");
    let (table, _) = attr(&original, "");
    original.truncate(table);
    fs::write(&path, &original).unwrap();
    let mut query = q.clone();
    query["source_path"] = json!(path);
    assert_eq!(
        call("resolve_deep_ids", query.clone()).unwrap()["pixel_data_examined"],
        false
    );
    let (at, n) = attr(&original, "idManifest");
    let saved = original.clone();
    original[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    fs::write(&path, &original).unwrap();
    assert!(call("resolve_deep_ids", query.clone()).is_err());
    original = saved;
    original[at + n - 1] ^= 0x55;
    fs::write(&path, &original).unwrap();
    assert!(call("resolve_deep_ids", query).is_err());
    assert_eq!(fs::read(path).unwrap(), original);
}

#[test]
fn standard_deep_manifest_preserves_exact_attribute_and_prunes_only_complete_groups() {
    let d = Dir::new();
    let src = fixture("id_manifest.exr");
    let source = fs::read(&src).unwrap();
    let (at, size) = attr(&source, "idManifest");
    let exact = &source[at..at + size];
    let out = d.path("preserve.exr");
    let q = json!({"source_path":src,"path":out,"id_manifest_policy":"preserve","data_window":[1,0,2,0],"compression":"zips"});
    let r = call("extract_deep_channels", q.clone()).unwrap();
    assert_eq!(r["id_manifest"]["retained_entries"], 145);
    assert_eq!(r["id_manifest"]["original_attribute_bytes_preserved"], true);
    assert_eq!(r["id_manifest"]["sample_presence_examined"], false);
    let got = fs::read(&out).unwrap();
    let (pos, n) = attr(&got, "idManifest");
    assert_eq!(&got[pos..pos + n], exact);
    assert_eq!(
        call(
            "resolve_deep_ids",
            json!({"source_path":out,"id_channel":"objectid0","id_high_channel":"objectid1"})
        )
        .unwrap()["group_entry_count"],
        141
    );
    let mut prune = q.clone();
    prune["id_manifest_policy"] = json!("prune");
    prune["channels"] = json!([
        "A",
        "B",
        "G",
        "R",
        "Z",
        "objectid0",
        "objectid1",
        "materialid"
    ]);
    prune["tile_size"] = json!([2, 1]);
    let r = call("extract_deep_channels", prune.clone()).unwrap();
    assert_eq!(
        r["id_manifest"]["retained_groups"],
        json!([["objectid0", "objectid1"], ["materialid"]])
    );
    assert_eq!(
        r["id_manifest"]["omitted_groups"],
        json!([["particleid0", "particleid1"]])
    );
    assert_eq!(r["id_manifest"]["retained_entries"], 143);
    assert_eq!(r["id_manifest"]["omitted_entries"], 2);
    assert_eq!(
        r["id_manifest"]["original_attribute_bytes_preserved"],
        false
    );
    assert_eq!(r["id_manifest"]["original_dictionary_kept_in_output"], true);
    assert_eq!(r["id_manifest"]["privacy_sanitization"], false);
    let r = call(
        "resolve_deep_ids",
        json!({"source_path":out,"id_channel":"materialid"}),
    )
    .unwrap();
    assert_eq!(r["entries"][0]["id"], "0x70000000");
    assert_eq!(r["entries"][1]["components"]["material"], "wood");
    assert!(call(
        "resolve_deep_ids",
        json!({"source_path":out,"id_channel":"particleid0","id_high_channel":"particleid1"})
    )
    .is_err());
    prune["channels"] = json!(["A", "B", "G", "R", "Z"]);
    let r = call("extract_deep_channels", prune).unwrap();
    assert_eq!(r["id_manifest"]["output_present"], false);
    assert_eq!(r["id_manifest"]["omitted_entries"], 145);
    let got = fs::read(&out).unwrap();
    assert!(!got
        .windows(b"idManifest\0".len())
        .any(|w| w == b"idManifest\0"));
    let r = call(
        "extract_deep_channels",
        json!({"source_path":src,"path":out}),
    )
    .unwrap();
    assert_eq!(r["id_manifest"]["policy"], "drop");
    assert_eq!(r["id_manifest"]["parsed"], false);
    assert_eq!(fs::read(&src).unwrap(), source);
}

#[test]
fn standard_deep_manifest_rejects_half_groups_opaque_copy_and_malformed_data_without_clobber() {
    let d = Dir::new();
    let src = fixture("id_manifest.exr");
    let source = fs::read(&src).unwrap();
    let out = d.path("prior.exr");
    fs::write(&out, b"previous master").unwrap();
    let base = json!({"source_path":src,"path":out,"id_manifest_policy":"preserve"});
    for (policy, channels) in [
        ("preserve", json!(["A", "objectid0", "objectid1"])),
        ("prune", json!(["A", "objectid0"])),
        ("preserve", json!(["A", "particleid1"])),
        ("prune", json!(["objectid0", "objectid1", "particleid0"])),
    ] {
        let mut q = base.clone();
        q["id_manifest_policy"] = json!(policy);
        q["channels"] = channels;
        assert!(call("extract_deep_channels", q).is_err());
        assert_eq!(fs::read(&out).unwrap(), b"previous master");
    }
    let mut q = base.clone();
    q["metadata_keys"] = json!(["idManifest"]);
    assert!(call("extract_deep_channels", q.clone()).is_err());
    q.as_object_mut().unwrap().remove("id_manifest_policy");
    assert!(call("extract_deep_channels", q).is_err());
    let mut q = base.clone();
    q["source_path"] = json!(fixture("id_64_pair.exr"));
    assert!(call("extract_deep_channels", q).is_err());
    let bad = d.path("bad.exr");
    let (at, n) = attr(&source, "idManifest");
    for corruption in 0..4 {
        let mut malformed = source.clone();
        match corruption {
            0 => malformed[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes()),
            1 => malformed[at + n - 1] ^= 0x55,
            2 => {
                let name = malformed
                    .windows(b"idManifest\0idmanifest\0".len())
                    .position(|b| b == b"idManifest\0idmanifest\0")
                    .unwrap();
                malformed[name + 11..name + 21].copy_from_slice(b"wrong_type");
            }
            _ => {
                // An actual UINT declaration changed to equal-width FLOAT
                // in the complete source. Its group is omitted in our output
                // but the original binding still must be validated.
                let (start, n) = attr(&malformed, "channels");
                let offset = malformed[start..start + n]
                    .windows(b"particleid1\0".len())
                    .position(|b| b == b"particleid1\0")
                    .unwrap();
                let kind = start + offset + b"particleid1\0".len();
                malformed[kind..kind + 4].copy_from_slice(&2u32.to_le_bytes());
            }
        }
        fs::write(&bad, &malformed).unwrap();
        let mut q = base.clone();
        q["source_path"] = json!(bad);
        q["id_manifest_policy"] = json!("prune");
        q["channels"] = json!(["A", "objectid0", "objectid1"]);
        assert!(
            call("extract_deep_channels", q).is_err(),
            "corruption {corruption}"
        );
        assert_eq!(fs::read(&out).unwrap(), b"previous master");
        assert_eq!(fs::read(&bad).unwrap(), malformed);
    }
    assert_eq!(fs::read(&src).unwrap(), source);
}

#[test]
fn deep_component_alpha_independent_optics_preserve_signed_hdr_and_scalar_A_separately() {
    let d = Dir::new();
    let src = fixture("chromatic_component.exr");
    let old = fs::read(&src).unwrap();
    for part in 0..2 {
        let out = d.path(&format!("chromatic-{part}.exr"));
        let mut q = json!({"source_path":src,"source_part_index":part,"path":out,"association":"component_associated_scene_linear"});
        if part == 1 {
            q["layer"] = json!("studio.beauty");
        }
        let r = call("flatten_deep_chromatic", q).unwrap();
        assert_eq!(r["source_samples"], 10);
        assert_eq!(r["ignored_channels"], 1);
        assert_eq!(r["standard_scalar_rgba_over_compatible"], false);
        let (maps, flags) = named_flat_planes(&out, 6, 1, 0);
        assert_eq!(maps.len(), 7);
        // Colored front point over opaque white; one component-associated
        // signed/emissive point; homogeneous slab clipped halfway by an
        // opaque surface; concurrent slabs; signed HDR cancellation; empty.
        for (n, expected) in [
            ("R", vec![0.25, 0.5, 1. + 2. / 3., 0.875, 1., 0.]),
            (
                "G",
                vec![
                    0.75,
                    -0.25,
                    0.75 + 2. * 4. / 7.,
                    (0.5 + 4f64.ln() / 0.75) * 0.75 / 4f64.ln(),
                    0.,
                    0.,
                ],
            ),
            ("B", vec![1., 2., 0.5, 4., 0., 0.]),
            ("A", vec![1., 0.25, 1., 0.625, 0., 0.]),
            ("AR", vec![1., 0.875, 1., 0.875, 0., 0.]),
            ("AG", vec![1., 0.125, 1., 0.75, 0., 0.]),
            ("AB", vec![1., 0., 1., 1., 0., 0.]),
        ] {
            assert_eq!(flags[n], u8::from(n.starts_with("A")));
            for (&got, want) in maps[n].iter().zip(expected) {
                assert!((f64::from(got) - want).abs() < 2e-6, "{n}: {got} != {want}");
            }
        }
        let raw = fs::read(&out).unwrap();
        let (i, n) = attr(&raw, "kimoDeepChromatic");
        assert_eq!(&raw[i..i + n], b"component_associated_scene_linear_v1");
        let (i, n) = attr(&raw, "kimoAlphaMode");
        assert_eq!(&raw[i..i + n], b"component_associated");
        let (i, n) = attr(&raw, "colorInteropID");
        assert_eq!(&raw[i..i + n], b"lin_rec709_scene");
    }
    assert_eq!(fs::read(src).unwrap(), old);
}

#[test]
fn chromatic_deep_and_flat_color_scalarization_refused_but_explicit_data_legal() {
    let d = Dir::new();
    let src = fixture("chromatic_component.exr");
    let out = d.path("chromatic.exr");
    let base = json!({"source_path":src,"source_part_index":0,"path":out,"association":"component_associated_scene_linear"});
    call("flatten_deep_chromatic", base.clone()).unwrap();
    let prior = d.path("previous.exr");
    fs::write(&prior, b"previous master").unwrap();
    for (key, value) in [
        ("association", json!("scalar")),
        ("source_part_index", json!(1)),
        ("layer", json!("studio.beauty")),
        ("source_part_index", Value::Null),
    ] {
        let mut q = base.clone();
        q["path"] = json!(prior);
        q[key] = value;
        assert!(call("flatten_deep_chromatic", q).is_err());
        assert_eq!(fs::read(&prior).unwrap(), b"previous master");
    }
    let err = call(
        "flatten_deep_exr",
        json!({"source_path":src,"source_part_index":0,"path":prior,
        "source_channels":{"r":"R","g":"G","b":"B","a":"A"}}),
    )
    .unwrap_err();
    assert!(err.contains("component-alpha"), "{err}");
    let err = call(
        "remap_deep_density",
        json!({"source_path":src,"source_part_index":0,"path":prior,
        "opacity_channel":"A","color_passes":[{"r":"R","g":"G","b":"B"}],"density_scale":0.5}),
    )
    .unwrap_err();
    assert!(err.contains("component-alpha"), "{err}");
    let err=call("mask_deep_ids",json!({"source_path":src,"source_part_index":0,"path":prior,
        "opacity_channel":"A","color_passes":[{"r":"R","g":"G","b":"B"}],"id_channel":"object.ID","id_domain":"uint32","ids":["0x00000001"],"mode":"remove"})).unwrap_err();
    assert!(err.contains("component-alpha"), "{err}");
    let color = json!({"source_path":out,"path":prior,"part_index":0,"channels":{"r":"R","g":"G","b":"B","a":"A"},"domain":"color","alpha_mode":"straight"});
    let err = call("extract_exr_channels", color).unwrap_err();
    assert!(err.contains("component-alpha"), "{err}");
    assert_eq!(fs::read(&prior).unwrap(), b"previous master");
    let data = d.path("component_data.exr");
    call(
        "extract_exr_channels",
        json!({"source_path":out,"path":data,"part_index":0,
        "channels":{"r":"AR","g":"AG","b":"AB","a":"A"},"domain":"data","alpha_mode":"straight"}),
    )
    .unwrap();
    let p = pixels(&data);
    assert_eq!(p[1], [0.875, 0.125, 0., 0.25]);
    assert_eq!(p[3], [0.875, 0.75, 1., 0.625]);
}

fn reviewed_chromatic_plate(path: &Path) -> Value {
    json!({"source_path":path,"sha256":kimo_core::deps::sha256_hex(&fs::read(path).unwrap())})
}
#[test]
fn sdk_chromatic_flat_over_exact_order_metadata_tiny_opacity_and_hdr_cancellation() {
    let d = Dir::new();
    let src = [
        fixture("chromatic_over_front.exr"),
        fixture("chromatic_over_middle.exr"),
        fixture("chromatic_over_back.exr"),
    ];
    let before = src.each_ref().map(|p| fs::read(p).unwrap());
    let out = d.path("over.exr");
    let plates: Vec<_> = src.iter().map(|p| reviewed_chromatic_plate(p)).collect();
    let r = call(
        "composite_chromatic_exr",
        json!({"plates":plates,"path":out}),
    )
    .unwrap();
    assert_eq!(
        r["sha256"],
        kimo_core::deps::sha256_hex(&fs::read(&out).unwrap())
    );
    assert_eq!(r["input_consumed_bytes_and_final_full_sha_verified"], true);
    assert_eq!(r["standard_scalar_rgba_over_compatible"], false);
    assert_eq!(r["data_window"], json!([-2, 3, 3, 4]));
    assert_eq!(r["display_window"], json!([-3, 2, 4, 5]));
    let (m, flags) = named_flat_planes(&out, 6, 2, 3);
    for n in ["A", "AB", "AG", "AR"] {
        assert_eq!(flags[n], 1);
    }
    assert_eq!(
        [m["R"][0], m["G"][0], m["B"][0], m["A"][0]],
        [0.75, 4.5, 11., 1.]
    );
    assert_eq!(m["R"][2], 1.); // MAX + one - MAX, signed HDR
    assert!(m["A"][3] > 5.99e-35 && m["A"][3] < 6.01e-35);
    assert!(m["AR"][3] > 5.99e-30 && m["AR"][3] < 6.01e-30);
    assert_eq!([m["R"][4], m["G"][4], m["B"][4]], [1., 2., 3.]);
    let raw = fs::read(&out).unwrap();
    for n in [
        "colorInteropID",
        "ocioColorSpace",
        "chromaticities",
        "whiteLuminance",
        "adoptedNeutral",
        "worldToCamera",
        "dataWindow",
        "displayWindow",
        "kimoDeepChromatic",
        "kimoAlphaMode",
    ] {
        let (a, k) = attr(&before[0], n);
        let (b, j) = attr(&raw, n);
        assert_eq!(&before[0][a..a + k], &raw[b..b + j], "{n}");
    }
    let rev = d.path("reverse.exr");
    let mut reverse = plates.clone();
    reverse.reverse();
    call(
        "composite_chromatic_exr",
        json!({"plates":reverse,"path":rev}),
    )
    .unwrap();
    let (m2, _) = named_flat_planes(&rev, 6, 2, 3);
    assert_eq!([m2["R"][0], m2["G"][0], m2["B"][0]], [4., 8., 16.]);
    let chain = d.path("chain.exr");
    let chained = call(
        "composite_chromatic_exr",
        json!({"plates":[plates[0],{"source_path":out,"sha256":r["sha256"]}],"path":chain}),
    )
    .unwrap();
    assert_eq!(
        chained["sha256"],
        kimo_core::deps::sha256_hex(&fs::read(&chain).unwrap())
    );
    assert_eq!(src.each_ref().map(|p| fs::read(p).unwrap()), before);
}

#[test]
fn chromatic_flat_over_refuses_wrong_digest_same_stat_changed_source_hidden_invalid_and_clobber() {
    let d = Dir::new();
    let front = fixture("chromatic_over_front.exr");
    let middle = fixture("chromatic_over_middle.exr");
    let back = fixture("chromatic_over_back.exr");
    let warm = d.path("warm.exr");
    let copy = d.path("copy.exr");
    fs::copy(&middle, &copy).unwrap();
    let base = vec![
        reviewed_chromatic_plate(&front),
        reviewed_chromatic_plate(&copy),
        reviewed_chromatic_plate(&back),
    ];
    call(
        "composite_chromatic_exr",
        json!({"plates":base,"path":warm}),
    )
    .unwrap();
    let prior = fs::read(&warm).unwrap();
    assert!(call(
        "composite_chromatic_exr",
        json!({"plates":base,"path":warm})
    )
    .is_err());
    assert_eq!(fs::read(&warm).unwrap(), prior);
    let original = fs::read(&copy).unwrap();
    let modified = fs::metadata(&copy).unwrap().modified().unwrap();
    let mut changed = original.clone();
    let n = changed.len();
    changed[n - 1] ^= 1;
    fs::write(&copy, &changed).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&copy)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let rejected = d.path("rejected.exr");
    assert!(call(
        "composite_chromatic_exr",
        json!({"plates":base,"path":rejected})
    )
    .unwrap_err()
    .contains("SHA256"));
    assert!(!rejected.exists());

    // A well-hashed source with changed declared white luminance is
    // incompatible, even when pixel words are otherwise byte-identical.
    let (at, _) = attr(&original, "whiteLuminance");
    changed = original.clone();
    changed[at..at + 4].copy_from_slice(&120f32.to_le_bytes());
    fs::write(&copy, &changed).unwrap();
    let q = json!({"plates":[reviewed_chromatic_plate(&front),reviewed_chromatic_plate(&copy)],"path":rejected});
    assert!(call("composite_chromatic_exr", q)
        .unwrap_err()
        .contains("metadata"));
    assert!(!rejected.exists());
    // The fifth source pixel is hidden by the fully opaque front plate.
    // Its nonfinite blue word must still be rejected before publication.
    changed = original.clone();
    let table = attr(&changed, "").0;
    let row = u64::from_le_bytes(changed[table..table + 8].try_into().unwrap()) as usize;
    let pixel = row + 8 + (4 * 6 + 4) * 4; // B is the fifth lexicographic native channel.
    changed[pixel..pixel + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    fs::write(&copy, &changed).unwrap();
    let q = json!({"plates":[reviewed_chromatic_plate(&front),reviewed_chromatic_plate(&copy)],"path":rejected});
    assert!(call("composite_chromatic_exr", q)
        .unwrap_err()
        .contains("finite original"));
    assert!(!rejected.exists());
    // Two transparent f32::MAX red emitters overflow the output domain.
    let q = json!({"plates":[reviewed_chromatic_plate(&front),reviewed_chromatic_plate(&front)],"path":rejected});
    assert!(call("composite_chromatic_exr", q)
        .unwrap_err()
        .contains("FLOAT32 range"));
    assert!(!rejected.exists());
    assert_eq!(fs::read(&warm).unwrap(), prior);
}

fn chromatic_deep_merge_args(sources: &[PathBuf], path: &Path) -> Value {
    json!({
        "plates": sources.iter().map(|p| reviewed_chromatic_plate(p)).collect::<Vec<_>>(),
        "path":path, "association":"component_associated_scene_linear",
        "coincident_points":"preserve_simultaneous_samples"
    })
}

#[test]
fn sdk_chromatic_deep_merge_native_bits_simultaneous_ties_and_optical_flatten() {
    let d = Dir::new();
    let src: Vec<_> = (0..3)
        .map(|i| fixture(&format!("chromatic_deep_merge_{i}.exr")))
        .collect();
    let before: Vec<_> = src.iter().map(|p| fs::read(p).unwrap()).collect();
    // Normalize only the three independently SDK-authored inputs into NONE
    // scanlines for the independent native-bit reader, not optical flatten.
    let native: Vec<_> = src
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let normalized = d.path(&format!("native-{i}.exr"));
            call(
                "extract_deep_channels",
                json!({"source_path":p,"path":normalized}),
            )
            .unwrap();
            native_scan(&normalized, 6, 2)
        })
        .collect();
    let mut flattened = None;
    for (label, order, compression) in [
        ("forward", vec![0, 1, 2], "none"),
        ("reverse", vec![2, 1, 0], "zips"),
    ] {
        let sources: Vec<_> = order.iter().map(|&i| src[i].clone()).collect();
        let out = d.path(&format!("{label}.exr"));
        let mut q = chromatic_deep_merge_args(&sources, &out);
        q["compression"] = json!(compression);
        let r = call("merge_deep_chromatic", q).unwrap();
        assert_eq!(r["input_samples"], 21);
        assert_eq!(r["output_deep_samples"], 21);
        assert_eq!(r["volume_samples"], 6);
        assert_eq!(r["point_samples"], 15);
        assert_eq!(r["coincident_point_samples_beyond_first"], 4);
        assert_eq!(r["reviewed_snapshot_and_final_source_sha_verified"], true);
        assert_eq!(r["standard_scalar_rgba_over_compatible"], false);
        assert_eq!(
            r["sha256"],
            kimo_core::deps::sha256_hex(&fs::read(&out).unwrap())
        );
        let bytes = fs::read(&out).unwrap();
        for n in [
            "colorInteropID",
            "ocioColorSpace",
            "chromaticities",
            "whiteLuminance",
            "adoptedNeutral",
            "worldToCamera",
            "dataWindow",
            "displayWindow",
            "kimoDeepChromatic",
            "kimoAlphaMode",
        ] {
            let (a, k) = attr(&before[0], n);
            let (b, j) = attr(&bytes, n);
            assert_eq!(&before[0][a..a + k], &bytes[b..b + j], "{n}");
        }
        let scan = if compression == "zips" {
            let path = d.path("reverse-none.exr");
            call(
                "extract_deep_channels",
                json!({"source_path":out,"path":path}),
            )
            .unwrap();
            path
        } else {
            out.clone()
        };
        let (channels, pixels) = native_scan(&scan, 6, 2);
        assert_eq!(channels, native[0].0);
        let z = channels.iter().position(|c| c.name == "Z").unwrap();
        let back = channels.iter().position(|c| c.name == "ZBack").unwrap();
        for (i, p) in pixels.iter().enumerate() {
            let mut expected: Vec<_> = order
                .iter()
                .flat_map(|&j| native[j].1[i].iter().cloned())
                .collect();
            // Stable sorting in physical depth, including signed zero ties;
            // opposite request order must reverse otherwise simultaneous
            // point-record ordering, not physically layer the points.
            expected.sort_by(|a, b| {
                f32::from_bits(a[z])
                    .partial_cmp(&f32::from_bits(b[z]))
                    .unwrap()
                    .then_with(|| {
                        f32::from_bits(a[back])
                            .partial_cmp(&f32::from_bits(b[back]))
                            .unwrap()
                    })
            });
            assert_eq!(p, &expected, "native words at pixel {i}");
        }
        let scalar = d.path(&format!("{label}-scalar.exr"));
        assert!(
            call("flatten_deep_exr", json!({"source_path":out,"path":scalar}))
                .unwrap_err()
                .contains("component-alpha")
        );
        assert!(!scalar.exists());
        let flat = d.path(&format!("{label}-flat.exr"));
        call("flatten_deep_chromatic",json!({"source_path":out,"path":flat,"association":"component_associated_scene_linear"})).unwrap();
        let (m, _) = named_flat_planes(&flat, 6, 2, 3);
        // Signed HDR cancellation; two coincident opaque points use equal
        // weight at their common physical position, not request-order OVER.
        assert_eq!(m["R"][2], 1.);
        assert_eq!(m["A"][7], 1.);
        assert_eq!(m["R"][7], 0.75);
        assert_eq!(m["G"][7], 0.375);
        assert_eq!(m["B"][7], 0.875);
        assert_eq!(m["R"][3], 0.);
        if let Some(old) = &flattened {
            assert_eq!(&m, old)
        } else {
            flattened = Some(m)
        }
    }
    assert_eq!(
        src.iter().map(|p| fs::read(p).unwrap()).collect::<Vec<_>>(),
        before
    );
}

#[test]
fn reviewed_chromatic_deep_merge_refuses_overlap_hidden_invalid_stale_inputs_and_clobber() {
    let d = Dir::new();
    let first = fixture("chromatic_deep_merge_0.exr");
    let other = fixture("chromatic_deep_merge_1.exr");
    let third = fixture("chromatic_deep_merge_2.exr");
    let copy = d.path("copy.exr");
    fs::copy(&first, &copy).unwrap();
    let sources = vec![copy.clone(), other, third];
    let output = d.path("master.exr");
    let q = chromatic_deep_merge_args(&sources, &output);
    call("merge_deep_chromatic", q.clone()).unwrap();
    let prior = fs::read(&output).unwrap();
    assert!(call("merge_deep_chromatic", q.clone()).is_err());
    assert_eq!(fs::read(&output).unwrap(), prior);
    let reject = d.path("reject.exr");
    let mut stale = q.clone();
    stale["path"] = json!(reject);
    let stamp = fs::metadata(&copy).unwrap().modified().unwrap();
    let old = fs::read(&copy).unwrap();
    let mut changed = old.clone();
    let n = changed.len();
    changed[n - 1] ^= 1;
    fs::write(&copy, &changed).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&copy)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    assert!(call("merge_deep_chromatic", stale)
        .unwrap_err()
        .contains("SHA256"));
    assert!(!reject.exists());
    for (channel, word, error) in [
        ("Z", 2.5f32.to_le_bytes(), "overlap"),
        ("AR", 1.5f32.to_le_bytes(), "opacity"),
        ("B", f32::NAN.to_le_bytes(), "nonfinite"),
        ("ZBack", 0.5f32.to_le_bytes(), "ZBack"),
    ] {
        let b = corrupt_first_native_word(&first, channel, &word, 6, 2);
        fs::write(&copy, &b).unwrap();
        assert!(call(
            "merge_deep_chromatic",
            chromatic_deep_merge_args(&sources, &reject)
        )
        .unwrap_err()
        .contains(error));
        assert!(!reject.exists());
        assert_eq!(fs::read(&copy).unwrap(), b);
    }
    assert_eq!(fs::read(&output).unwrap(), prior);
    assert!(fs::read_dir(&d.0).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".kimo-render-")));
}

fn chromatic_stack_args(sources: &[PathBuf], path: &Path) -> Value {
    json!({
        "plates":sources.iter().map(|p|reviewed_chromatic_plate(p)).collect::<Vec<_>>(),
        "path":path,"association":"component_associated_scene_linear",
        "overlap_model":"homogeneous_optical_depth","coincident_points":"simultaneous_optical_samples"
    })
}

#[test]
fn sdk_chromatic_stack_overlapping_volumes_interior_points_and_opaque_ties_match_independent_oracle(
) {
    let d = Dir::new();
    let src: Vec<_> = (0..3)
        .map(|i| fixture(&format!("chromatic_stack_{i}.exr")))
        .collect();
    let before: Vec<_> = src.iter().map(|p| fs::read(p).unwrap()).collect();
    let mut previous = None;
    // The analytic expected columns were independently calculated from
    // homogeneous Beer–Lambert interval integrals of the SDK fixture's
    // stored HALF/FLOAT original values. No tidy/flat intermediate oracle.
    for (i, order) in [vec![0, 1, 2], vec![2, 1, 0], vec![1, 2, 0]]
        .iter()
        .enumerate()
    {
        let inputs: Vec<_> = order.iter().map(|&j| src[j].clone()).collect();
        let path = d.path(&format!("stack-{i}.exr"));
        let result = call(
            "flatten_deep_chromatic_stack",
            chromatic_stack_args(&inputs, &path),
        )
        .unwrap();
        assert_eq!(result["source_samples"], 23);
        assert_eq!(result["volume_samples"], 8);
        assert_eq!(result["point_samples"], 15);
        assert_eq!(result["max_combined_pixel_samples"], 4);
        assert_eq!(result["intermediate_flat_or_tidy_rounding"], false);
        assert_eq!(
            result["reviewed_snapshot_and_final_source_sha_verified"],
            true
        );
        assert_eq!(result["standard_scalar_rgba_over_compatible"], false);
        assert_eq!(result["data_window"], json!([-2, 3, 3, 4]));
        let raw = fs::read(&path).unwrap();
        assert_eq!(result["sha256"], kimo_core::deps::sha256_hex(&raw));
        for n in [
            "colorInteropID",
            "ocioColorSpace",
            "chromaticities",
            "whiteLuminance",
            "adoptedNeutral",
            "worldToCamera",
            "dataWindow",
            "displayWindow",
            "kimoDeepChromatic",
            "kimoAlphaMode",
        ] {
            let (a, k) = attr(&before[0], n);
            let (b, j) = attr(&raw, n);
            assert_eq!(&before[0][a..a + k], &raw[b..b + j], "{n}");
        }
        let (m, flags) = named_flat_planes(&path, 6, 2, 3);
        for n in ["A", "AB", "AG", "AR"] {
            assert_eq!(flags[n], 1);
        }
        for (n, want) in [
            (
                "R",
                [
                    1.1995784, 3., 1., 0., 3., 0.625, 0.5, 1.0203134, 0., 0., 0., 0.,
                ],
            ),
            (
                "G",
                [
                    0.89646423, 0.5, 0., 0., 1.1399333, 0.625, 0.25, 1.34375, 0., 0., 0., 0.25,
                ],
            ),
            (
                "B",
                [
                    1.4128157, 0.875, 0., 0., 0.92388207, 0.625, 1., 1.0688769, 0., 0., 0., 0.5,
                ],
            ),
            (
                "A",
                [
                    1.,
                    0.671875,
                    0.,
                    0.,
                    0.671875,
                    f32::from_bits(2),
                    1.,
                    0.8125,
                    0.,
                    0.,
                    0.,
                    0.25,
                ],
            ),
            (
                "AR",
                [
                    1.,
                    1.,
                    0.,
                    0.,
                    1.,
                    f32::from_bits(2),
                    1.,
                    0.90625,
                    0.,
                    0.,
                    0.,
                    0.,
                ],
            ),
            (
                "AG",
                [1., 1., 0., 0., 0.71875, 0., 1., 0.671875, 0., 0., 0., 0.5],
            ),
            (
                "AB",
                [
                    1.,
                    1.,
                    0.,
                    0.,
                    0.625,
                    f32::from_bits(2),
                    1.,
                    0.78125,
                    0.,
                    0.,
                    0.,
                    0.,
                ],
            ),
        ] {
            for (&got, want) in m[n].iter().zip(want) {
                assert!(
                    (got - want).abs() <= 2e-7 * want.abs().max(1.),
                    "{n}: {got} != {want}"
                );
            }
        }
        // Preserve tiny FLOAT alpha, signed HDR cancellation and per-color
        // coincident opaque multiplicity exactly, including independent A.
        assert_eq!(m["A"][5].to_bits(), 2);
        assert_eq!(m["AB"][5].to_bits(), 2);
        assert_eq!(m["AR"][5].to_bits(), 2);
        assert_eq!(m["R"][2], 1.);
        assert_eq!(m["R"][1], 3.);
        assert_eq!(m["G"][1], 0.5);
        assert_eq!(m["B"][1], 0.875);
        assert_eq!(m["A"][1], 0.671875);
        if let Some(old) = &previous {
            assert_eq!(&raw, old)
        } else {
            previous = Some(raw)
        }
        let rejected = d.path(&format!("scalar-{i}.exr"));
        let err = call(
            "extract_exr_channels",
            json!({"source_path":path,"path":rejected,"part_index":0,
            "channels":{"r":"R","g":"G","b":"B","a":"A"},"domain":"color","alpha_mode":"straight"}),
        )
        .unwrap_err();
        assert!(err.contains("component-alpha"), "{err}");
        assert!(!rejected.exists());
    }
    let union = d.path("unsupported-native-union.exr");
    assert!(call(
        "merge_deep_chromatic",
        chromatic_deep_merge_args(&src, &union)
    )
    .unwrap_err()
    .contains("overlap"));
    assert!(!union.exists());
    assert_eq!(
        src.iter().map(|p| fs::read(p).unwrap()).collect::<Vec<_>>(),
        before
    );
}

#[test]
fn reviewed_chromatic_stack_limits_source_pins_and_invalid_optics_fail_transactionally() {
    let d = Dir::new();
    let first = fixture("chromatic_stack_0.exr");
    let copy = d.path("copy.exr");
    fs::copy(&first, &copy).unwrap();
    let paths = vec![
        copy.clone(),
        fixture("chromatic_stack_1.exr"),
        fixture("chromatic_stack_2.exr"),
    ];
    let prior = d.path("prior.exr");
    let q = chromatic_stack_args(&paths, &prior);
    call("flatten_deep_chromatic_stack", q.clone()).unwrap();
    let original = fs::read(&prior).unwrap();
    assert!(call("flatten_deep_chromatic_stack", q.clone()).is_err());
    let reject = d.path("reject.exr");
    let mut pending = q;
    pending["path"] = json!(reject);
    for which in 0..3 {
        let mut session = Session::new();
        match which {
            0 => session.resource_limits.max_samples = 22, // each source fits; aggregate does not
            1 => session.resource_limits.max_pixels = 11,
            _ => session.resource_limits.memory_bytes = 1 << 20,
        }
        assert!(dispatch(&mut session, "flatten_deep_chromatic_stack", &pending).is_err());
        assert!(!reject.exists());
    }
    let stamp = fs::metadata(&copy).unwrap().modified().unwrap();
    let mut bytes = fs::read(&copy).unwrap();
    let n = bytes.len();
    bytes[n - 1] ^= 1;
    fs::write(&copy, &bytes).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&copy)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    assert!(call("flatten_deep_chromatic_stack", pending)
        .unwrap_err()
        .contains("SHA256"));
    assert!(!reject.exists());
    for (channel, word, error) in [
        ("AR", 1.5f32.to_le_bytes(), "opacity"),
        ("B", f32::NAN.to_le_bytes(), "nonfinite"),
        ("ZBack", 0.5f32.to_le_bytes(), "ZBack"),
    ] {
        let b = corrupt_first_native_word(&first, channel, &word, 6, 2);
        fs::write(&copy, &b).unwrap();
        assert!(call(
            "flatten_deep_chromatic_stack",
            chromatic_stack_args(&paths, &reject)
        )
        .unwrap_err()
        .contains(error));
        assert!(!reject.exists());
        assert_eq!(fs::read(&copy).unwrap(), b);
    }
    assert_eq!(fs::read(&prior).unwrap(), original);
    assert!(fs::read_dir(&d.0).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".kimo-render-")));
}

fn chromatic_finish_row(frame: i64, source: &Path, background: Option<&Path>) -> Value {
    let mut row = reviewed_chromatic_plate(source);
    row["frame"] = json!(frame);
    if let Some(b) = background {
        row["opaque_background"] =
            json!({"path":b,"sha256":kimo_core::deps::sha256_hex(&fs::read(b).unwrap())});
    }
    row
}
fn chromatic_finish_args(out: &Path, rows: Vec<Value>) -> Value {
    json!({"output_dir":out,"width":18,"height":16,"first_frame":1001,
        "rate":{"num":24000,"den":1001},"gamut":0,"reference_white_nits":100.,"frames":rows})
}

#[test]
fn sdk_chromatic_finish_opaque_native_sequence_exact_words_and_editorial_replay() {
    let d = Dir::new();
    let source = fixture("chromatic_finish_translucent.exr");
    let opaque = fixture("chromatic_finish_opaque.exr");
    let bg = fixture("chromatic_finish_bg_rgb.exr");
    let tile = fixture("chromatic_finish_bg_rgba.exr");
    let before = [&source, &opaque, &bg, &tile].map(|p| fs::read(p).unwrap());
    let finished = d.path("finished");
    let q = chromatic_finish_args(
        &finished,
        vec![
            chromatic_finish_row(1001, &source, Some(&bg)),
            chromatic_finish_row(1002, &opaque, None),
            chromatic_finish_row(1003, &source, Some(&tile)),
        ],
    );
    let r = call("finish_chromatic_exr_sequence", q).unwrap();
    assert_eq!(r["ordinary_scene_linear_sequence"], true);
    assert_eq!(r["opaque_alpha"], 1);
    let package = &r["package"];
    let manifest = fs::read(finished.join("manifest.json")).unwrap();
    assert_eq!(
        package["manifest_sha256"],
        kimo_core::deps::sha256_hex(&manifest)
    );
    let m: Value = serde_json::from_slice(&manifest).unwrap();
    assert_eq!(m["schema"], "kimo.verified-exr-sequence.1");
    assert_eq!(m["rate"], json!({"num":24000,"den":1001}));
    assert_eq!(m["alpha"], "straight");
    assert_eq!(m["first_frame"], 1001);
    assert_eq!(m["frames"].as_array().unwrap().len(), 3);
    let images: Vec<_> = (1001..=1003)
        .map(|i| finished.join(format!("frame_{i:08}.exr")))
        .collect();
    let decoded: Vec<_> = images.iter().map(|p| pixels(p)).collect();
    assert_eq!(
        decoded[0][0].map(f32::to_bits),
        [-0.0f32, -0.0, 0.5, 1.].map(f32::to_bits)
    );
    assert_eq!(decoded[0][1], [0.59375, -0.4375, 2.3125, 1.]);
    assert_eq!(
        decoded[0][2].map(f32::to_bits),
        [-0.0f32, 2., -1., 1.].map(f32::to_bits)
    );
    assert_eq!(
        decoded[1][2].map(f32::to_bits),
        [-0.0f32, 2., -1., 1.].map(f32::to_bits)
    );
    assert_eq!(decoded[2][1], [1.0625, -0.625, 2.875, 1.]);
    for (i, path) in images.iter().enumerate() {
        assert!(decoded[i].iter().all(|p| p[3] == 1.));
        let bytes = fs::read(path).unwrap();
        assert_eq!(
            package["frames"][i]["sha256"],
            kimo_core::deps::sha256_hex(&bytes)
        );
        let (a, n) = attr(&bytes, "kimoAlphaMode");
        assert_eq!(&bytes[a..a + n], b"straight");
        assert!(!bytes
            .windows(b"kimoDeepChromatic".len())
            .any(|v| v == b"kimoDeepChromatic"));
        let raw: Vec<_> = decoded[i]
            .iter()
            .flat_map(|p| p.iter().flat_map(|v| v.to_le_bytes()))
            .collect();
        assert_eq!(
            package["frames"][i]["straight_rgba_f32le_sha256"],
            kimo_core::deps::sha256_hex(&raw)
        );
    }
    let mut session = Session::new();
    let fps = 24000.0 / 1001.0;
    dispatch(
        &mut session,
        "new_project",
        &json!({"width":18,"height":16,"fps":fps,"render_quality":"current"}),
    )
    .unwrap();
    dispatch(
        &mut session,
        "set_color_pipeline",
        &json!({"settings":{"enabled":true,"working_gamut":0,"input_gamut":0,"input_transfer":1}}),
    )
    .unwrap();
    let track = dispatch(&mut session, "add_track", &json!({})).unwrap()["track_id"].clone();
    let mut q = json!({"directory":finished,"manifest_sha256":package["manifest_sha256"],"track_id":track,"record_start_frame":7,"dry_run":true});
    let plan = dispatch(&mut session, "ingest_verified_exr_sequence", &q).unwrap();
    q["dry_run"] = json!(false);
    let imported = dispatch(&mut session, "ingest_verified_exr_sequence", &q).unwrap();
    assert_eq!(plan["frames"], imported["frames"]);
    for i in 0..3 {
        assert_eq!(imported["frames"][i]["source_frame"], 1001 + i);
        assert_eq!(imported["frames"][i]["record_frame"], 7 + i);
        assert_eq!(
            imported["frames"][i]["decoded_straight_rgba_f32le_sha256"],
            package["frames"][i]["straight_rgba_f32le_sha256"]
        );
    }
    let replay = d.path("replay");
    dispatch(
        &mut session,
        "export_scene_linear_exr_sequence",
        &json!({"dest_dir":replay,"start_frame":7,"frame_count":3,"alpha_mode":"associated"}),
    )
    .unwrap();
    for (i, want) in decoded.iter().enumerate() {
        assert_eq!(
            &pixels(&replay.join(format!("frame_{:08}.exr", 7 + i))),
            want
        );
    }
    assert_eq!(
        [&source, &opaque, &bg, &tile].map(|p| fs::read(p).unwrap()),
        before
    );
}

#[test]
fn chromatic_opaque_finish_late_unresolved_stale_source_and_bounds_never_publish_partial_package() {
    let d = Dir::new();
    let source = fixture("chromatic_finish_translucent.exr");
    let opaque = fixture("chromatic_finish_opaque.exr");
    let bg = fixture("chromatic_finish_bg_rgb.exr");
    let copy = d.path("copy.exr");
    fs::copy(&source, &copy).unwrap();
    let finished = d.path("finished");
    let first = chromatic_finish_row(1001, &copy, Some(&bg));
    let q = chromatic_finish_args(&finished, vec![first.clone()]);
    call("finish_chromatic_exr_sequence", q.clone()).unwrap();
    let prior = fs::read(finished.join("manifest.json")).unwrap();
    assert!(call("finish_chromatic_exr_sequence", q).is_err());
    assert_eq!(fs::read(finished.join("manifest.json")).unwrap(), prior);
    let rejected = d.path("late-unresolved");
    assert!(call(
        "finish_chromatic_exr_sequence",
        chromatic_finish_args(
            &rejected,
            vec![first.clone(), chromatic_finish_row(1002, &source, None),]
        )
    )
    .unwrap_err()
    .contains("not fully opaque"));
    assert!(!rejected.exists());
    let wrong = d.path("tagged-background");
    assert!(call(
        "finish_chromatic_exr_sequence",
        chromatic_finish_args(
            &wrong,
            vec![chromatic_finish_row(1001, &opaque, Some(&source))]
        )
    )
    .is_err());
    assert!(!wrong.exists());
    for which in 0..2 {
        let mut s = Session::new();
        if which == 0 {
            s.resource_limits.max_samples = 575;
        } else {
            s.resource_limits.memory_bytes = 1024;
        }
        assert!(dispatch(
            &mut s,
            "finish_chromatic_exr_sequence",
            &chromatic_finish_args(&rejected, vec![first.clone()])
        )
        .is_err());
        assert!(!rejected.exists());
    }
    let stamp = fs::metadata(&copy).unwrap().modified().unwrap();
    let mut b = fs::read(&copy).unwrap();
    let n = b.len();
    b[n - 1] ^= 1;
    fs::write(&copy, &b).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&copy)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    assert!(call(
        "finish_chromatic_exr_sequence",
        chromatic_finish_args(&rejected, vec![first])
    )
    .unwrap_err()
    .contains("SHA256"));
    assert!(!rejected.exists());
    assert_eq!(fs::read(finished.join("manifest.json")).unwrap(), prior);
    assert!(fs::read_dir(&d.0).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".kimo-verified-sequence-")));
}

#[cfg(any(unix, windows))]
#[test]
fn reviewed_chromatic_sources_and_backdrops_refuse_linked_files_before_publish() {
    fn link_file(target: &Path, link: &Path) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link)
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(target, link)
        }
    }
    let d = Dir::new();
    let source = fixture("chromatic_finish_translucent.exr");
    let background = fixture("chromatic_finish_bg_rgb.exr");
    let source_link = d.path("component-link.exr");
    let background_link = d.path("backdrop-link.exr");
    // Windows may lack SeCreateSymbolicLinkPrivilege and Developer Mode.
    // Do not substitute a regular file and claim that exercises a reparse
    // point; only skip that platform's link fixture on the known privilege
    // failure. The same regression runs unconditionally on Unix.
    match link_file(&source, &source_link) {
        #[cfg(windows)]
        Err(e) if e.raw_os_error() == Some(1314) => {
            eprintln!("Windows link fixture unavailable: {e}");
            return;
        }
        x => x.unwrap(),
    }
    link_file(&background, &background_link).unwrap();
    let source_before = fs::read(&source).unwrap();
    let background_before = fs::read(&background).unwrap();
    let output = d.path("finish");
    for row in [
        chromatic_finish_row(1001, &source_link, Some(&background)),
        chromatic_finish_row(1001, &source, Some(&background_link)),
    ] {
        let error = call(
            "finish_chromatic_exr_sequence",
            chromatic_finish_args(&output, vec![row]),
        )
        .unwrap_err();
        assert!(
            error.contains("nonsymlink") || error.contains("reparse-point"),
            "{error}"
        );
        assert!(!output.exists());
    }
    let output = d.path("over.exr");
    let error = call(
        "composite_chromatic_exr",
        json!({"plates":[reviewed_chromatic_plate(&source_link),reviewed_chromatic_plate(&source)],"path":output}),
    )
    .unwrap_err();
    assert!(
        error.contains("nonsymlink") || error.contains("reparse-point"),
        "{error}"
    );
    assert!(!output.exists());
    let deep0 = fixture("chromatic_deep_merge_0.exr");
    let deep1 = fixture("chromatic_deep_merge_1.exr");
    let deep_link = d.path("deep-link.exr");
    link_file(&deep0, &deep_link).unwrap();
    let output = d.path("merge.exr");
    let error = call(
        "merge_deep_chromatic",
        chromatic_deep_merge_args(&[deep_link, deep1], &output),
    )
    .unwrap_err();
    assert!(
        error.contains("nonsymlink") || error.contains("reparse-point"),
        "{error}"
    );
    assert!(!output.exists());
    assert_eq!(fs::read(&source).unwrap(), source_before);
    assert_eq!(fs::read(&background).unwrap(), background_before);
}

fn light_group_args(source: &Path, path: &Path) -> Value {
    json!({"source_path":source,"path":path,"sha256":kimo_core::deps::sha256_hex(&fs::read(source).unwrap()),
        "association":"scalar_associated_scene_linear","additive_group_contract":"reviewed_disjoint_additive_contributions_in_beauty",
        "opacity_channel":"A","beauty":{"r":"R","g":"G","b":"B"},
        "groups":[{"channels":{"r":"key.R","g":"key.G","b":"key.B"},"gain":[0.,1.5,1e-20]},
                  {"channels":{"r":"fill.R","g":"fill.G","b":"fill.B"},"gain":[0.,0.5,1.]}],
        "metadata_keys":["studio.note"]})
}
#[test]
fn sdk_deep_light_groups_reweight_native_samples_with_exact_id_and_hdr_residual() {
    let d = Dir::new();
    let source = fixture("deep_light_groups_scan.exr");
    let original = fs::read(&source).unwrap();
    let (channels, native) = native_scan(&source, 6, 2);
    let slot = |n: &str| channels.iter().position(|c| c.name == n).unwrap();
    let output = d.path("reweighted.exr");
    let q = light_group_args(&source, &output);
    let r = call("reweight_deep_light_groups", q.clone()).unwrap();
    assert_eq!(r["source_samples"], 13);
    assert_eq!(r["output_deep_samples"], 13);
    assert_eq!(
        r["native_opacity_depth_ID_and_unedited_bits_preserved"],
        true
    );
    assert_eq!(r["id_manifest"]["original_attribute_bytes_preserved"], true);
    let (out_ch, got) = native_scan(&output, 6, 2);
    assert_eq!(out_ch, channels);
    // Independent SDK-authored sample: original beauty R=1, key R=MAX,
    // fill R=-MAX, both exact zero gain. One must remain, not 0; the
    // formerly <f64-epsilon gain of key B=0.5 leaves a representable 5e-21.
    assert_eq!(got[2][0][slot("R")], 1f32.to_bits());
    assert_eq!(got[2][0][slot("B")], (5e-21f32).to_bits());
    assert_eq!(got[2][0][slot("key.R")], 0);
    assert_eq!(got[2][0][slot("fill.R")], 0);
    assert_eq!(got[2][0][slot("key.B")], (5e-21f32).to_bits());
    for (old, new) in native.iter().zip(&got) {
        assert_eq!(old.len(), new.len());
        for (a, b) in old.iter().zip(new) {
            for n in [
                "A",
                "Z",
                "ZBack",
                "objectid0",
                "objectid1",
                "utility.half",
                "fill.B",
            ] {
                assert_eq!(a[slot(n)], b[slot(n)], "unmodified native {n}");
            }
            let f = |n: &str| f64::from(f32::from_bits(a[slot(n)]));
            // Dyadic G values and 0.5/1.5 gains admit an exact small oracle.
            let g = (f("G") + 0.5 * f("key.G") - 0.5 * f("fill.G")) as f32;
            if g != 0.0 {
                assert_eq!(b[slot("G")], g.to_bits());
            }
        }
    }
    let raw = fs::read(&output).unwrap();
    for name in [
        "channels",
        "idManifest",
        "dataWindow",
        "displayWindow",
        "worldToCamera",
        "worldToNDC",
        "chromaticities",
        "whiteLuminance",
        "studio.note",
    ] {
        let (a, n) = attr(&original, name);
        let (b, m) = attr(&raw, name);
        assert_eq!(&original[a..a + n], &raw[b..b + m], "{name}");
    }
    let mut reversed = q.clone();
    reversed["path"] = json!(d.path("reverse.exr"));
    reversed["groups"].as_array_mut().unwrap().reverse();
    call("reweight_deep_light_groups", reversed).unwrap();
    assert_eq!(fs::read(d.path("reverse.exr")).unwrap(), raw);
    let replay = d.path("flat.exr");
    call("flatten_deep_exr",json!({"source_path":output,"path":replay,"source_channels":{"r":"R","g":"G","b":"B","a":"A"}})).unwrap();
    assert!(pixels(&replay).iter().flatten().all(|f| f.is_finite()));
    let unity = d.path("unity.exr");
    let mut identical = q;
    identical["path"] = json!(unity);
    for group in identical["groups"].as_array_mut().unwrap() {
        group["gain"] = json!([1.0, 1.0, 1.0]);
    }
    let r = call("reweight_deep_light_groups", identical).unwrap();
    assert_eq!(r["changed_samples"], 0);
    assert_eq!(native_scan(&unity, 6, 2), (channels, native));
    assert_eq!(fs::read(&source).unwrap(), original);
}

#[test]
fn reviewed_deep_light_group_tiled_and_refusal_leave_originals_intact() {
    let d = Dir::new();
    let source = fixture("deep_light_groups_tile.exr");
    let old = fs::read(&source).unwrap();
    let dst = d.path("reweighted-tile.exr");
    let mut q = light_group_args(&source, &dst);
    q["tile_size"] = json!([4, 1]);
    q["compression"] = json!("zips");
    let receipt = call("reweight_deep_light_groups", q.clone()).unwrap();
    assert_eq!(receipt["format"], "deeptile");
    let previous = fs::read(&dst).unwrap();
    assert!(call("reweight_deep_light_groups", q.clone()).is_err());
    assert_eq!(fs::read(&dst).unwrap(), previous);
    let normalized = d.path("native-none.exr");
    call(
        "extract_deep_channels",
        json!({"source_path":dst,"path":normalized,"id_manifest_policy":"preserve"}),
    )
    .unwrap();
    let (ch, pixels) = native_scan(&normalized, 6, 2);
    assert_eq!(pixels.iter().map(Vec::len).sum::<usize>(), 13);
    let r = ch.iter().position(|c| c.name == "R").unwrap();
    assert_eq!(pixels[2][0][r], 1f32.to_bits());
    let rejected = d.path("rejected.exr");
    q["path"] = json!(rejected);
    for (k, v) in [
        ("sha256", json!("0".repeat(64))),
        ("association", json!("component_associated_scene_linear")),
        ("additive_group_contract", json!("unreviewed")),
        ("metadata_keys", json!([])),
        ("opacity_channel", json!("key.A")),
        ("beauty", json!({"r":"key.R","g":"key.G","b":"key.B"})),
    ] {
        let mut fault = q.clone();
        fault[k] = v;
        assert!(call("reweight_deep_light_groups", fault).is_err());
        assert!(!rejected.exists());
    }
    let mut overflow = q.clone();
    overflow["groups"][0]["gain"] = json!([2., 1., 1.]);
    assert!(call("reweight_deep_light_groups", overflow)
        .unwrap_err()
        .contains("FLOAT range"));
    assert!(!rejected.exists());
    for which in 0..2 {
        let mut s = Session::new();
        if which == 0 {
            s.resource_limits.max_samples = 12;
        } else {
            s.resource_limits.memory_bytes = 1024;
        }
        assert!(dispatch(&mut s, "reweight_deep_light_groups", &q).is_err());
        assert!(!rejected.exists());
    }
    let copy = d.path("copy.exr");
    fs::copy(&source, &copy).unwrap();
    let stale = light_group_args(&copy, &rejected);
    let stamp = fs::metadata(&copy).unwrap().modified().unwrap();
    let mut b = fs::read(&copy).unwrap();
    let n = b.len();
    b[n - 1] ^= 1;
    fs::write(&copy, b).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&copy)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    assert!(call("reweight_deep_light_groups", stale)
        .unwrap_err()
        .contains("SHA256"));
    assert!(!rejected.exists());
    assert_eq!(fs::read(&dst).unwrap(), previous);
    assert_eq!(fs::read(&source).unwrap(), old);
}

#[test]
fn sdk_deep_light_group_exact_float_midpoints_subnormal_gain_and_overflow() {
    let d = Dir::new();
    let source = fixture("deep_light_groups_rounding.exr");
    let overflow_source = fixture("deep_light_groups_overflow.exr");
    let original = fs::read(&source).unwrap();
    let other_original = fs::read(&overflow_source).unwrap();
    let run = |label: &str, src: &Path, kg: [f64; 3], fg: [f64; 3]| {
        let output = d.path(&format!("{label}.exr"));
        let mut q = light_group_args(src, &output);
        q["groups"][0]["gain"] = json!(kg);
        q["groups"][1]["gain"] = json!(fg);
        call("reweight_deep_light_groups", q).unwrap();
        native_scan(&output, 6, 2)
    };
    let (ch, words) = run("exact-midpoints", &source, [2.; 3], [2.; 3]);
    let slot = |n: &str| ch.iter().position(|c| c.name == n).unwrap();
    let bits = |pixel: usize, n: &str| words[pixel][0][slot(n)];
    // ASWF SDK-authored values: exact rational oracle lies just above/below
    // the actual F32 midpoint, or exactly at a ties-to-even midpoint. A
    // rounded f64 intermediate loses the decisive 2^-60 term.
    assert_eq!(
        [bits(0, "R"), bits(0, "G"), bits(0, "B")],
        [0x3f800001, 0xbf800001, 0x3f800000]
    );
    assert_eq!(
        [bits(1, "R"), bits(1, "G"), bits(1, "B")],
        [0x3f800002, 0xbf800002, 0x3f800000]
    );
    assert_eq!([bits(2, "R"), bits(2, "G")], [0x7f7fffff, 0xff7fffff]);
    // Product exact rational is midpoint + 2^-70, despite rounded f64
    // product equalling the midpoint. Both signed group words round up in
    // magnitude; exact half-min-subnormal goes to signed zero instead.
    let gain = f64::from_bits(0x3fef_ffff_e000_0040);
    let (_, words) = run("group-midpoints", &source, [gain, gain, 0.5], [1.; 3]);
    assert_eq!(
        [
            words[4][0][slot("key.R")],
            words[4][0][slot("key.G")],
            words[4][0][slot("key.B")]
        ],
        [0x3f800001, 0xbf800001, 0]
    );
    let tiny = f64::from_bits(1); // exact lowest positive binary64 gain
    let (_, words) = run("tiny-gain-midpoint", &source, [tiny, tiny, 1.], [1.; 3]);
    assert_eq!(
        [words[3][0][slot("R")], words[3][0][slot("G")]],
        [0x3f800001, 0xbf800001]
    );
    assert_eq!(
        [words[3][0][slot("key.R")], words[3][0][slot("key.G")]],
        [0, 0x80000000]
    );
    let just_over_half = f64::from_bits(0.5f64.to_bits() + 1);
    let (_, words) = run("subnormal-neighbor", &source, [just_over_half; 3], [1.; 3]);
    assert_eq!(
        [words[5][0][slot("key.R")], words[5][0][slot("key.G")]],
        [1, 0x80000001]
    );
    let below = f64::from_bits(0x3ff0_0000_0800_0008);
    let above = f64::from_bits(0x3ff0_0000_0800_0009);
    let (_, words) = run(
        "group-overflow-just-below",
        &overflow_source,
        [below, below, 1.],
        [1.; 3],
    );
    assert_eq!(
        [words[0][0][slot("key.R")], words[0][0][slot("key.G")]],
        [0x7f7fffff, 0xff7fffff]
    );
    let prior = d.path("exact-midpoints.exr");
    let baseline = fs::read(&prior).unwrap();
    for (label, src, kg, fg) in [
        ("beauty-overflow-tie", &source, [2.; 3], [1.; 3]),
        ("beauty-overflow-above", &source, [2.; 3], [0.; 3]),
        (
            "group-overflow-above",
            &overflow_source,
            [above, above, 1.],
            [1.; 3],
        ),
    ] {
        let path = d.path(&format!("{label}.exr"));
        let mut q = light_group_args(src, &path);
        q["groups"][0]["gain"] = json!(kg);
        q["groups"][1]["gain"] = json!(fg);
        assert!(call("reweight_deep_light_groups", q)
            .unwrap_err()
            .contains("FLOAT range"));
        assert!(!path.exists());
    }
    assert_eq!(fs::read(&prior).unwrap(), baseline);
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(fs::read(&overflow_source).unwrap(), other_original);
}

fn object_shot_row(frame: i64, p: &Path) -> Value {
    let bytes = fs::read(p).unwrap();
    json!({"frame":frame,"source_path":p,"bytes":bytes.len(),"sha256":kimo_core::deps::sha256_hex(&bytes)})
}
fn object_shot_sources() -> Vec<PathBuf> {
    (1001..=1004)
        .map(|f| fixture(&format!("object_sequence/object_{f}.exr")))
        .collect()
}
fn object_shot_args(out: &Path, sources: &[PathBuf]) -> Value {
    json!({"output_dir":out,"width":16,"height":16,"first_frame":1001,
        "rate":{"num":24000,"den":1001},"gamut":0,"reference_white_nits":100.,
        "association":"scalar_associated_scene_linear","overlap_model":"homogeneous_optical_depth",
        "coincident_points":"simultaneous_optical_samples","id_channel":"objectid0","id_high_channel":"objectid1",
        "selection":[{"asset":"hero","material":"red"},{"asset":"wake","material":"foam"}],
        "frames":sources.iter().enumerate().map(|(i,p)|object_shot_row(1001+i as i64,p)).collect::<Vec<_>>()})
}
fn raw_rgba_sha(values: &[[f32; 4]]) -> String {
    let bytes: Vec<_> = values
        .iter()
        .flat_map(|p| p.iter().flat_map(|v| v.to_le_bytes()))
        .collect();
    kimo_core::deps::sha256_hex(&bytes)
}
#[test]
fn sdk_verified_deep_object_shot_exact_original_colors_occlusion_and_transparent_replay() {
    let d = Dir::new();
    let out = d.path("object");
    let source = object_shot_sources();
    let originals: Vec<_> = source.iter().map(|p| fs::read(p).unwrap()).collect();
    let r = call(
        "render_verified_deep_object_sequence",
        object_shot_args(&out, &source),
    )
    .unwrap();
    let manifest: Value =
        serde_json::from_slice(&fs::read(out.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["alpha"], "associated");
    assert_eq!(manifest["rate"], json!({"num":24000,"den":1001}));
    assert_eq!(r["proof"]["selected"][0]["id"], "0x80000001ffffffff");
    assert_eq!(r["proof"]["selected"][1]["id"], "0x70000001abcdef01");
    assert_eq!(r["proof"]["id_manifest_lifetime"], "shot");
    assert_eq!(r["proof"]["aggregate_source_samples"], 2048);
    let frames: Vec<_> = (1001..=1004)
        .map(|f| pixels(&out.join(format!("frame_{f:08}.exr"))))
        .collect();
    for (i, px) in frames.iter().enumerate() {
        assert_eq!(px.len(), 256);
        // Complete independently authored associated FLOAT oracle. Non-dyadic
        // Beer-Lambert intervals permit one adjacent FLOAT code for platform
        // libm differences, never a broad epsilon which could hide tiny alpha.
        let raw = fs::read(fixture(&format!(
            "object_sequence/expected_{}.f32le",
            1001 + i
        )))
        .unwrap();
        assert_eq!(raw.len(), px.len() * 16);
        for (actual, bits) in px.iter().flatten().zip(raw.chunks_exact(4)) {
            let expected = f32::from_le_bytes(bits.try_into().unwrap());
            assert!(
                *actual == expected
                    || (actual.is_finite()
                        && expected.is_finite()
                        && actual.is_sign_negative() == expected.is_sign_negative()
                        && actual.to_bits().abs_diff(expected.to_bits()) <= 1),
                "frame {i}: got {actual}, expected {expected}"
            );
        }
        assert_eq!(
            r["proof"]["frames"][i]["native_associated_rgba_f32le_sha256"],
            raw_rgba_sha(px)
        );
        let mut straight = px.clone();
        for p in &mut straight {
            if p[3] != 0. {
                let a = p[3];
                p[..3].iter_mut().for_each(|v| *v /= a);
            }
        }
        assert_eq!(
            r["package"]["frames"][i]["straight_rgba_f32le_sha256"],
            raw_rgba_sha(&straight)
        );
    }
    assert_eq!(frames[0][0], [1., -0.125, 0.25, 0.25]);
    assert_eq!(frames[0][1], [0.; 4]); // other ID has same low UINT
    assert_eq!(frames[0][2], [2., -0.25, 0.125, 0.5]); // coincident opaque limit
    let tiny = 2f32.powi(-100);
    assert_eq!(frames[0][6], [2. * tiny, -tiny, tiny / 2., tiny]);
    assert!(frames[3].iter().all(|p| *p == [0.; 4]));
    let mut s = Session::new();
    dispatch(
        &mut s,
        "new_project",
        &json!({"width":16,"height":16,"fps":24000./1001.,"render_quality":"current"}),
    )
    .unwrap();
    dispatch(&mut s,"set_color_pipeline",&json!({"settings":{"enabled":true,"working_gamut":0,"input_gamut":0,"input_transfer":0,"tone_map":false,"gamut_compress":false}})).unwrap();
    let track = dispatch(&mut s, "add_track", &json!({})).unwrap()["track_id"].clone();
    let mut q = json!({"directory":out,"manifest_sha256":r["package"]["manifest_sha256"],"track_id":track,"record_start_frame":7,"dry_run":true});
    let before = serde_json::to_vec(&s.project).unwrap();
    let plan = dispatch(&mut s, "ingest_verified_exr_sequence", &q).unwrap();
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    q["dry_run"] = json!(false);
    let data = dispatch(&mut s, "ingest_verified_exr_sequence", &q).unwrap();
    assert_eq!(plan["frames"], data["frames"]);
    let after = serde_json::to_vec(&s.project).unwrap();
    dispatch(&mut s, "undo", &json!({})).unwrap();
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    dispatch(&mut s, "redo", &json!({})).unwrap();
    assert_eq!(after, serde_json::to_vec(&s.project).unwrap());
    let saved = d.path("reviewed.kimo");
    dispatch(&mut s, "save_project", &json!({"path":saved})).unwrap();
    for label in ["native", "reloaded"] {
        if label == "reloaded" {
            dispatch(&mut s, "load_project", &json!({"path":saved})).unwrap();
        }
        let replay = d.path(label);
        dispatch(
            &mut s,
            "export_scene_linear_exr_sequence",
            &json!({"dest_dir":replay,"start_frame":7,"frame_count":4,"alpha_mode":"associated"}),
        )
        .unwrap();
        for (i, px) in frames.iter().enumerate() {
            // Ordinary picture pipeline explicitly stores straight internally;
            // its exact associated replay is the two native FLOAT operations,
            // not a promise of inverse rounding for every arbitrary pixel.
            let mut want = px.clone();
            for p in &mut want {
                let a = p[3];
                if a != 0. {
                    p[..3].iter_mut().for_each(|v| *v = (*v / a) * a);
                }
            }
            let got = pixels(&replay.join(format!("frame_{:08}.exr", 7 + i)));
            assert_eq!(got, want, "{label} frame {i}");
        }
    }
    for (p, bytes) in source.iter().zip(originals) {
        assert_eq!(fs::read(p).unwrap(), bytes);
    }
}

#[test]
fn verified_deep_object_shot_rejects_late_identity_clock_and_unrepresentable_optics() {
    let d = Dir::new();
    let source = object_shot_sources();
    let out = d.path("rejected");
    for (fault, expected) in [
        ("remap", "mapping"),
        ("frame_lifetime", "lifetime"),
        ("ambiguous", "ambiguous"),
        ("unknown", "undeclared"),
        ("emission", "zero-alpha emission"),
        ("unassociate_overflow", "unassociation overflow"),
        ("clock", "clock marker"),
        ("rate", "frame rate"),
        ("wrong_color", "Color Interop ID"),
        ("straight", "alpha marker"),
    ] {
        let mut bad = source.clone();
        bad[3] = fixture(&format!("object_sequence/{fault}.exr"));
        let got = call(
            "render_verified_deep_object_sequence",
            object_shot_args(&out, &bad),
        )
        .unwrap_err();
        assert!(got.contains(expected), "{fault}: {got}");
        assert!(!out.exists());
        assert!(fs::read_dir(&d.0).unwrap().next().is_none());
    }
    let single = fixture("object_sequence/single_uint32.exr");
    let mut q = object_shot_args(&out, &[single]);
    q["id_channel"] = json!("objectid");
    q.as_object_mut().unwrap().remove("id_high_channel");
    let result = call("render_verified_deep_object_sequence", q.clone()).unwrap();
    assert_eq!(result["proof"]["selected"][0]["id"], "0xf1111111");
    assert_eq!(
        pixels(&out.join("frame_00001001.exr"))[0],
        [1., -0.125, 0.25, 0.25]
    );
    let prior = fs::read(out.join("manifest.json")).unwrap();
    assert!(call("render_verified_deep_object_sequence", q).is_err());
    assert_eq!(fs::read(out.join("manifest.json")).unwrap(), prior);
}

#[test]
fn sdk_deep_object_contribution_exact_rational_midpoints_subnormals_and_overflow() {
    let d = Dir::new();
    let path = fixture("object_sequence/rounding.exr");
    let out = d.path("rounded");
    call(
        "render_verified_deep_object_sequence",
        object_shot_args(&out, &[path]),
    )
    .unwrap();
    let actual = pixels(&out.join("frame_00001001.exr"));
    // Official SDK original point samples, exact independent rational
    // weighted contributions and IEEE nearest-even storage. A binary64
    // midpoint would round the first two adversarial colors incorrectly.
    let raw = fs::read(fixture("object_sequence/expected_rounding.f32le")).unwrap();
    let words: Vec<_> = actual
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    assert_eq!(words, raw);
    assert_eq!(
        actual[0].map(f32::to_bits),
        [0x3f800001, 0xbf800001, 0x3f800000, 0x3f000000]
    );
    assert_eq!(
        actual[1].map(f32::to_bits),
        [0x3f800000, 0xbf800000, 0x3f800000, 0x3f000000]
    );
    assert_eq!(
        actual[2].map(f32::to_bits),
        [0x7f7fffff, 0xff7fffff, 0, 0x3f800000]
    );
    let invalid = d.path("overflow");
    let err = call(
        "render_verified_deep_object_sequence",
        object_shot_args(&invalid, &[fixture("object_sequence/overflow.exr")]),
    )
    .unwrap_err();
    assert!(err.contains("finite FLOAT storage"), "{err}");
    assert!(!invalid.exists());
}

const CHROMATIC_GRADE: &str = "grade_verified_chromatic_deep_object_sequence";
fn grade_fixture(name: &str) -> PathBuf {
    fixture(&format!("chromatic_object_grade/{name}"))
}
fn grade_args(out: &Path, rows: &[(&str, Option<&str>)]) -> Value {
    let mut q = object_shot_args(
        out,
        &rows
            .iter()
            .map(|(s, _)| grade_fixture(s))
            .collect::<Vec<_>>(),
    );
    q["association"] = json!("component_associated_scene_linear");
    q["gain_rgb"] = json!([2., 0.5, 4.]);
    for (i, (_, bg)) in rows.iter().enumerate() {
        if let Some(name) = bg {
            let p = grade_fixture(name);
            let b = fs::read(&p).unwrap();
            q["frames"][i]["opaque_background"] =
                json!({"path":p,"bytes":b.len(),"sha256":kimo_core::deps::sha256_hex(&b)});
        }
    }
    q
}
fn check_chromatic_grade_frame(dir: &Path, frame: i64, oracle: &str, exact: bool) {
    let px = pixels(&dir.join(format!("frame_{frame:08}.exr")));
    let expected = fs::read(grade_fixture(oracle)).unwrap();
    assert_eq!(px.len() * 16, expected.len());
    for (real, bits) in px.iter().flatten().zip(expected.chunks_exact(4)) {
        let v = f32::from_le_bytes(bits.try_into().unwrap());
        assert!(
            real.to_bits() == v.to_bits()
                || (!exact
                    && (*real == v
                        || (real.is_finite()
                            && v.is_finite()
                            && real.is_sign_negative() == v.is_sign_negative()
                            && real.to_bits().abs_diff(v.to_bits()) <= 1))),
            "{oracle}: {real:?} versus {v:?}"
        );
    }
}
#[test]
fn sdk_chromatic_object_grade_complete_transport_selective_gain_and_exact_opaque_output() {
    let d = Dir::new();
    let rows = [
        ("deep-0.exr", Some("back-0.exr")),
        ("deep-1.exr", Some("back-1.exr")),
    ];
    let out = d.path("result");
    let cfg = grade_args(&out, &rows);
    let r = call(CHROMATIC_GRADE, cfg.clone()).unwrap();
    assert_eq!(r["proof"]["selected"][0]["id"], "0x80000001ffffffff");
    assert_eq!(r["proof"]["selected"][1]["id"], "0x70000001abcdef01");
    let manifest: Value =
        serde_json::from_slice(&fs::read(out.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["alpha"], "straight");
    check_chromatic_grade_frame(&out, 1001, "grade-0.f32le", false);
    check_chromatic_grade_frame(&out, 1002, "grade-1.f32le", false);
    let un = d.path("unity");
    let mut un_cfg = grade_args(&un, &rows);
    un_cfg["gain_rgb"] = json!([1., 1., 1.]);
    let u = call(CHROMATIC_GRADE, un_cfg).unwrap();
    for i in 0..rows.len() {
        let key = "transmission_r_g_b_general_f64le_sha256";
        assert!(r["proof"]["frames"][i][key].as_str().is_some());
        assert_eq!(r["proof"]["frames"][i][key], u["proof"]["frames"][i][key]);
        assert_ne!(
            r["package"]["frames"][i]["sha256"],
            u["package"]["frames"][i]["sha256"]
        );
    }
    let existing = fs::read(out.join("manifest.json")).unwrap();
    assert!(call(CHROMATIC_GRADE, cfg).is_err());
    assert_eq!(fs::read(out.join("manifest.json")).unwrap(), existing);
    let out = d.path("without-bg");
    let mut q = grade_args(&out, &[("opaque.exr", None)]);
    q["id_channel"] = json!("objectid");
    q.as_object_mut().unwrap().remove("id_high_channel");
    call(CHROMATIC_GRADE, q).unwrap();
    check_chromatic_grade_frame(&out, 1001, "opaque.f32le", false);
}
#[test]
fn sdk_chromatic_object_grade_total_radiance_rounds_once_across_backdrop_and_scaled_originals() {
    let d = Dir::new();
    let out = d.path("dyadic");
    call(
        CHROMATIC_GRADE,
        grade_args(&out, &[("rounding.exr", Some("round-back.exr"))]),
    )
    .unwrap();
    check_chromatic_grade_frame(&out, 1001, "round.f32le", true);
    // Red residual 2^-48 would disappear if the deep coverage were flattened
    // or converted to scalar/FLOAT opacity first. The reviewed HDR backing
    // makes the true optical contribution 2^52 rather than zero.
    let residual = d.path("residual");
    call(
        CHROMATIC_GRADE,
        grade_args(&residual, &[("residual.exr", Some("residual-back.exr"))]),
    )
    .unwrap();
    check_chromatic_grade_frame(&residual, 1001, "residual.f32le", true);
}
#[test]
fn sdk_chromatic_object_grade_atomic_refusals_reference_pins_and_true_opacity() {
    let d = Dir::new();
    let out = d.path("no-partial");
    for (s, b, needle) in [
        ("deep-1.exr", None, "opaque background required"),
        ("deep-1.exr", Some("nonopaque.exr"), "unit opacity"),
        ("remap.exr", Some("back-1.exr"), "mapping"),
    ] {
        let q = grade_args(&out, &[("deep-0.exr", Some("back-0.exr")), (s, b)]);
        let e = call(CHROMATIC_GRADE, q).unwrap_err();
        assert!(e.contains(needle), "{e}");
        assert!(fs::read_dir(&d.0).unwrap().next().is_none());
    }
    let q = grade_args(&out, &[("underflow.exr", None)]);
    assert!(call(CHROMATIC_GRADE, q)
        .unwrap_err()
        .contains("actually opaque"));
    let args = grade_args(&out, &[("deep-0.exr", Some("back-0.exr"))]);
    for fault in 0..5 {
        let mut q = args.clone();
        match fault {
            0 => q["frames"][0]["opaque_background"]["sha256"] = json!("0".repeat(64)),
            1 => q["gain_rgb"] = json!([1., -1., 1.]),
            2 => q["association"] = json!("scalar_associated_scene_linear"),
            3 => q["frames"][0]["bytes"] = json!(8),
            _ => q["selection"] = json!([{"asset":"hero"}]),
        }
        assert!(call(CHROMATIC_GRADE, q).is_err());
        assert!(fs::read_dir(&d.0).unwrap().next().is_none());
    }
}

const DEEP_DELIVERY: &str = "grade_verified_deep_delivery_sequence";
fn delivery_args(out: &Path, rows: &[&str]) -> Value {
    let mut q = grade_args(out, &rows.iter().map(|s| (*s, None)).collect::<Vec<_>>());
    q["compression"] = json!("none");
    q
}
#[test]
fn sdk_deep_delivery_preserves_every_original_nonradiance_word_and_order() {
    let d = Dir::new();
    let dest = d.path("deep-shot");
    let cfg = delivery_args(&dest, &["deep-0.exr", "deep-1.exr"]);
    let r = call(DEEP_DELIVERY, cfg.clone()).unwrap();
    let m: Value = serde_json::from_slice(&fs::read(dest.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(m["schema"], "kimo.verified-deep-exr-sequence.1");
    assert_eq!(m["rate"], json!({"num":24000,"den":1001}));
    assert_eq!(r["package"]["manifest"], m);
    let src = grade_fixture("deep-0.exr");
    let dst = dest.join("frame_00001001.exr");
    let (ch, original) = native_scan(&src, 16, 16);
    let (fresh, after) = native_scan(&dst, 16, 16);
    assert_eq!(ch, fresh);
    let slot = |s: &str| ch.iter().position(|c| c.name == s).unwrap();
    let low = slot("objectid0");
    let high = slot("objectid1");
    let selected = [0x80000001ffffffffu64, 0x70000001abcdef01];
    let mut changes = 0;
    let mut picks = 0;
    for (a, b) in original.iter().zip(&after) {
        assert_eq!(a.len(), b.len());
        for (before, edited) in a.iter().zip(b) {
            let id = (u64::from(before[high]) << 32) | u64::from(before[low]);
            let picked = selected.contains(&id);
            picks += usize::from(picked);
            for (i, c) in ch.iter().enumerate() {
                let gain = match c.name.as_str() {
                    "R" => 2.,
                    "G" => 0.5,
                    "B" => 4.,
                    _ => 1.,
                };
                let expected = if picked && gain != 1. {
                    ((f64::from(f32::from_bits(before[i])) * gain) as f32).to_bits()
                } else {
                    before[i]
                };
                assert_eq!(edited[i], expected, "{}", c.name);
                changes += usize::from(edited[i] != before[i]);
            }
        }
    }
    assert!(changes > 0 && picks > 0);
    assert_eq!(
        r["proof"]["frames"][0]["original_raw"]["selected_records"],
        json!(picks)
    );
    assert_eq!(
        r["proof"]["frames"][0]["expected_edited_raw"],
        r["proof"]["frames"][0]["reopened_edited_raw"]
    );
    for (i, source) in ["deep-0.exr", "deep-1.exr"].iter().enumerate() {
        let a = fs::read(grade_fixture(source)).unwrap();
        let b = fs::read(dest.join(format!("frame_{:08}.exr", 1001 + i))).unwrap();
        let (x, n) = attr(&a, "idManifest");
        let (y, k) = attr(&b, "idManifest");
        assert_eq!(n, k);
        assert_eq!(&a[x..x + n], &b[y..y + k]);
    }
    // Reopen the delivered native shot against ordinary reviewed backing.
    let finished = d.path("finished");
    let mut finish = grade_args(
        &finished,
        &[
            ("deep-0.exr", Some("back-0.exr")),
            ("deep-1.exr", Some("back-1.exr")),
        ],
    );
    finish["gain_rgb"] = json!([1., 1., 1.]);
    for i in 0..2 {
        let f = dest.join(format!("frame_{:08}.exr", 1001 + i));
        let row = object_shot_row(1001 + i as i64, &f);
        for field in ["frame", "source_path", "bytes", "sha256"] {
            finish["frames"][i][field] = row[field].clone();
        }
    }
    call(CHROMATIC_GRADE, finish).unwrap();
    check_chromatic_grade_frame(&finished, 1001, "grade-0.f32le", false);
    check_chromatic_grade_frame(&finished, 1002, "grade-1.f32le", false);
    let previous = fs::read(dest.join("manifest.json")).unwrap();
    assert!(call(DEEP_DELIVERY, cfg).is_err());
    assert_eq!(fs::read(dest.join("manifest.json")).unwrap(), previous);
}
#[test]
fn sdk_deep_delivery_rejects_changed_mapping_sources_backdrop_and_invalid_radiance() {
    let d = Dir::new();
    let dest = d.path("nothing");
    let mut q = delivery_args(&dest, &["deep-0.exr", "remap.exr"]);
    assert!(call(DEEP_DELIVERY, q)
        .unwrap_err()
        .contains("semantics changed"));
    assert!(fs::read_dir(&d.0).unwrap().next().is_none());
    q = delivery_args(&dest, &["deep-0.exr"]);
    for fault in 0..5 {
        let mut bad = q.clone();
        match fault {
            0 => bad["frames"][0]["sha256"] = json!("0".repeat(64)),
            1 => bad["gain_rgb"] = json!([65., 1., 1.]),
            2 => {
                bad["frames"][0]["opaque_background"] =
                    grade_args(&dest, &[("deep-0.exr", Some("back-0.exr"))])["frames"][0]
                        ["opaque_background"]
                        .clone()
            }
            3 => bad["tile_size"] = json!([0, 3]),
            _ => bad["selection"] = json!([{"asset":"hero"}]),
        }
        assert!(call(DEEP_DELIVERY, bad).is_err());
        assert!(fs::read_dir(&d.0).unwrap().next().is_none());
    }
    let path = fixture("deep_delivery/overflow.exr");
    q["frames"][0] = object_shot_row(1001, &path);
    assert!(call(DEEP_DELIVERY, q)
        .unwrap_err()
        .contains("finite FLOAT storage"));
    assert!(fs::read_dir(&d.0).unwrap().next().is_none());
}

const CHROMATIC_DENSITY: &str = "remap_verified_chromatic_deep_density_sequence";
fn density_fixture(name: &str) -> PathBuf {
    fixture(&format!("chromatic_density/{name}"))
}
fn density_args(out: &Path, names: &[&str], scale: f64) -> Value {
    let paths: Vec<_> = names.iter().map(|n| density_fixture(n)).collect();
    let mut p = object_shot_args(out, &paths);
    p["association"] = json!("component_associated_scene_linear");
    p["density_contract"] = json!("scale_homogeneous_interval_extinction_and_emission_density");
    p["density_scale"] = json!(scale);
    p["compression"] = json!("none");
    p
}
#[test]
fn sdk_chromatic_density_scales_native_volume_opacity_and_emission_not_coverage_or_ids() {
    let d = Dir::new();
    let out = d.path("deep-density");
    let q = density_args(&out, &["volume-0.exr", "volume-1.exr"], 2.);
    let r = call(CHROMATIC_DENSITY, q.clone()).unwrap();
    assert_eq!(
        r["proof"]["model"],
        "reviewed_chromatic_homogeneous_density_delivery_v1"
    );
    assert!(r["proof"]
        .get("native_original_opacity_depth_id_order_verified")
        .is_none());
    let (a, src) = native_scan(&density_fixture("volume-0.exr"), 16, 16);
    let (b, edited) = native_scan(&out.join("frame_00001001.exr"), 16, 16);
    assert_eq!(a, b);
    let slot = |s: &str| a.iter().position(|c| c.name == s).unwrap();
    let selected = [0x80000001ffffffffu64, 0x70000001abcdef01];
    let mut changes = 0;
    let mut picks = 0;
    for (before, after) in src.iter().zip(&edited) {
        assert_eq!(before.len(), after.len());
        for (s, v) in before.iter().zip(after) {
            let id = (u64::from(s[slot("objectid1")]) << 32) | u64::from(s[slot("objectid0")]);
            let pick = selected.contains(&id);
            picks += usize::from(pick);
            for (i, ch) in a.iter().enumerate() {
                let expected = if !pick {
                    s[i]
                } else {
                    let av = match ch.name.as_str() {
                        "R" => Some("AR"),
                        "G" => Some("AG"),
                        "B" => Some("AB"),
                        _ => None,
                    };
                    if let Some(an) = av {
                        // Exact algebraic Beer-Lambert squared transmittance
                        // and source function. No log/exp or production solver.
                        let alpha = f32::from_bits(s[slot(an)]);
                        let val = f32::from_bits(s[i]);
                        ((f64::from(val) * (2. - f64::from(alpha))) as f32).to_bits()
                    } else if matches!(ch.name.as_str(), "A" | "AR" | "AG" | "AB") {
                        let alpha = f32::from_bits(s[i]);
                        if alpha == 0. {
                            s[i]
                        } else {
                            ((f64::from(alpha) * (2. - f64::from(alpha))) as f32).to_bits()
                        }
                    } else {
                        s[i]
                    }
                };
                assert_eq!(v[i], expected, "{}", ch.name);
                changes += usize::from(v[i] != s[i]);
            }
        }
    }
    assert!(changes > 0 && picks > 0);
    let proof = &r["proof"]["frames"][0];
    for key in [
        "pixel_sample_counts_u32le_sha256",
        "unselected_rgb_bytes_sha256",
        "unselected_opacity_bytes_sha256",
    ] {
        assert_eq!(
            proof["original_raw"][key],
            proof["reopened_edited_raw"][key]
        );
    }
    assert_ne!(
        proof["original_raw"]["selected_opacity_bytes_sha256"],
        proof["reopened_edited_raw"]["selected_opacity_bytes_sha256"]
    );
    assert_eq!(proof["expected_edited_raw"], proof["reopened_edited_raw"]);
    let s = fs::read(density_fixture("volume-0.exr")).unwrap();
    let v = fs::read(out.join("frame_00001001.exr")).unwrap();
    let (i, n) = attr(&s, "idManifest");
    let (j, m) = attr(&v, "idManifest");
    assert_eq!(m, n);
    assert_eq!(&s[i..i + n], &v[j..j + m]);
    let prior = fs::read(out.join("manifest.json")).unwrap();
    assert!(call(CHROMATIC_DENSITY, q).is_err());
    assert_eq!(fs::read(out.join("manifest.json")).unwrap(), prior);
}
#[test]
fn sdk_chromatic_density_unity_zero_finite_and_ambiguous_or_unrepresentable_refusals() {
    let d = Dir::new();
    let out = d.path("rejected");
    for (names, scale, err) in [
        (vec!["volume-0.exr", "point.exr"], 2., "point/coverage"),
        (vec!["volume-0.exr"], 0., "zero times infinite"),
        (vec!["underflow.exr"], 0.25, "FLOAT endpoint"),
        (vec!["saturate.exr"], 64., "FLOAT endpoint"),
        (vec!["half-alpha.exr"], 2., "FLOAT A"),
        (vec!["emission-overflow.exr"], 2., "finite FLOAT storage"),
    ] {
        let e = call(CHROMATIC_DENSITY, density_args(&out, &names, scale)).unwrap_err();
        assert!(e.contains(err), "{e}");
        assert!(fs::read_dir(&d.0).unwrap().next().is_none());
    }
    let unity = d.path("unity");
    let r = call(
        CHROMATIC_DENSITY,
        density_args(&unity, &["volume-0.exr"], 1.),
    )
    .unwrap();
    assert_eq!(
        r["proof"]["frames"][0]["original_raw"],
        r["proof"]["frames"][0]["reopened_edited_raw"]
    );
    let zero = d.path("zero-finite");
    let r = call(CHROMATIC_DENSITY, density_args(&zero, &["finite.exr"], 0.)).unwrap();
    assert_ne!(
        r["proof"]["frames"][0]["original_raw"]["selected_opacity_bytes_sha256"],
        r["proof"]["frames"][0]["reopened_edited_raw"]["selected_opacity_bytes_sha256"]
    );
    let (ch, px) = native_scan(&zero.join("frame_00001001.exr"), 16, 16);
    let slot = |s: &str| ch.iter().position(|c| c.name == s).unwrap();
    let selected = [0x80000001ffffffffu64, 0x70000001abcdef01];
    for v in px.iter().flatten() {
        let id = (u64::from(v[slot("objectid1")]) << 32) | u64::from(v[slot("objectid0")]);
        if selected.contains(&id) {
            for c in ["A", "AR", "AG", "AB", "R", "G", "B"] {
                assert_eq!(f32::from_bits(v[slot(c)]), 0.);
            }
        }
    }
}

const CHROMATIC_CONTRIBUTIONS: &str = "render_verified_chromatic_deep_contribution_sequence";

fn chromatic_shot_contribution_args(out: &Path, finish: bool) -> Value {
    let rows = (0..2)
        .map(|i| {
            let file = |layer: &str| fixture(&format!("chromatic_contributions/{layer}-{i}.exr"));
            let sources = ["Veil", "Flare", "Core"].map(|plate| {
                let p = file(plate);
                let bytes = fs::read(&p).unwrap();
                json!({"plate":plate, "source_path":p,"bytes":bytes.len(),
                    "sha256":kimo_core::deps::sha256_hex(&bytes)})
            });
            let mut row = json!({"frame":1001+i,"sources":sources});
            if finish {
                let p = file("back");
                let bytes = fs::read(&p).unwrap();
                row["opaque_background"] = json!({"path":p, "bytes":bytes.len(),
                    "sha256":kimo_core::deps::sha256_hex(&bytes)});
            }
            row
        })
        .collect::<Vec<_>>();
    let plates = ["Core", "Flare", "Veil"].map(|n| {
        json!({"name":n, "role":if n == "Veil" {"holdout"} else {"beauty"},
            "id_channel":"objectid0","id_high_channel":"objectid1"})
    });
    json!({"output_dir":out, "width":8,"height":2,"first_frame":1001,
        "rate":{"num":24000,"den":1001},"gamut":0,"reference_white_nits":100.0,
        "association":"component_associated_scene_linear","overlap_model":"homogeneous_optical_depth",
        "coincident_points":"simultaneous_optical_samples","plates":plates,"frames":rows})
}

#[test]
fn sdk_chromatic_contributions_joint_light_absorption_and_opaque_backing() {
    let d = Dir::new();
    let out = d.path("joint");
    let cfg = chromatic_shot_contribution_args(&out, true);
    let r = call(CHROMATIC_CONTRIBUTIONS, cfg).unwrap();
    assert_eq!(
        r["package"]["manifest"]["profile"],
        "named_additive_radiance_absorbed_fractions_and_full_transmission_not_over"
    );
    let plain = d.path("utilities-only");
    call(
        CHROMATIC_CONTRIBUTIONS,
        chromatic_shot_contribution_args(&plain, false),
    )
    .unwrap();
    assert!(!plain.join("beauty").exists());
    for i in 0..2 {
        let frame = format!("frame_{:08}.exr", 1001 + i);
        let path = out.join(&frame);
        assert_eq!(
            fs::read(&path).unwrap(),
            fs::read(plain.join(&frame)).unwrap()
        );
        let (planes, flags) = named_flat_planes(&path, 8, 2, 0);
        assert_eq!(planes.len(), 28);
        assert!(flags
            .iter()
            .all(|(n, flag)| *flag == u8::from(n.starts_with("ray.") || n.starts_with("abs."))));
        assert!(!planes.contains_key("A"));
        for c in ["R", "G", "B", "A"] {
            let t = &planes[&format!("ray.T{c}")];
            for x in 0..16 {
                let mass = ["Core", "Flare", "Veil"]
                    .iter()
                    .fold(f64::from(t[x]), |a, n| {
                        a + f64::from(planes[&format!("abs.{n}.{c}")][x])
                    });
                assert!((mass - 1.).abs() < 2e-7);
            }
            if c != "A" {
                assert!(planes[&format!("rad.Veil.{c}")].iter().all(|&v| v == 0.));
            }
        }
        // Exact analytic cases independent of either decoder: adding rounded
        // plate radiance would erase +1; general A cannot substitute for RGB.
        let at = |case: usize| (case + 6 - i) % 6;
        let x = at(0);
        assert_eq!(planes["rad.Core.R"][x] + planes["rad.Flare.R"][x], 0.);
        assert_eq!(planes["joint.R"][x], 1.);
        assert_eq!(
            pixels(&out.join("beauty").join(&frame))[x],
            [1.25, 0.375, -1.5, 1.]
        );
        let y = at(4);
        assert_eq!(planes["ray.TA"][y], 0.);
        assert_eq!(planes["ray.TR"][y], 1.);
        assert_eq!(planes["joint.R"][y], 2.);
        assert_eq!(planes["abs.Veil.A"][y], 1.);
        assert_eq!(planes["ray.TR"][at(2)], 0.);
        assert_eq!(planes["abs.Veil.R"][at(2)], 1. / 3.);
        assert_eq!(planes["joint.R"][at(2)], 0.5);
    }
}

#[test]
fn chromatic_contribution_refusals_preserve_prior_package_and_discard_staging() {
    let d = Dir::new();
    let keep = d.path("keep");
    let q = chromatic_shot_contribution_args(&keep, true);
    call(CHROMATIC_CONTRIBUTIONS, q.clone()).unwrap();
    let saved = fs::read(keep.join("manifest.json")).unwrap();
    assert!(call(CHROMATIC_CONTRIBUTIONS, q).is_err());
    let out = d.path("must-not-publish");
    for n in 0..4 {
        let mut q = chromatic_shot_contribution_args(&out, true);
        match n {
            0 => q["frames"][1]["sources"][0]["sha256"] = json!("0".repeat(64)),
            1 => q["plates"][1]["role"] = json!("holdout"),
            2 => q["frames"][1]
                .as_object_mut()
                .unwrap()
                .remove("opaque_background")
                .map(drop)
                .unwrap(),
            _ => {
                q["frames"][1]["sources"][1]["source_path"] =
                    q["frames"][0]["sources"][1]["source_path"].clone()
            }
        }
        let err = call(CHROMATIC_CONTRIBUTIONS, q).unwrap_err();
        assert!(
            err.contains(
                [
                    "SHA256",
                    "nonzero emission",
                    "all or no",
                    "duplicate original"
                ][n]
            ),
            "{err}"
        );
        assert!(!out.exists());
        assert_eq!(fs::read_dir(&d.0).unwrap().count(), 1);
    }
    assert_eq!(fs::read(keep.join("manifest.json")).unwrap(), saved);
}

const CHROMATIC_ID_PARTITIONS: &str = "render_verified_chromatic_deep_group_sequence";

fn chromatic_id_partition_args(out: &Path, finish: bool) -> Value {
    let mut q = chromatic_shot_contribution_args(out, finish);
    for (i, frame) in q["frames"].as_array_mut().unwrap().iter_mut().enumerate() {
        for row in frame["sources"].as_array_mut().unwrap().iter_mut() {
            let name = row["plate"].as_str().unwrap();
            let p = fixture(&format!("chromatic_id_partitions/{name}-{i}.exr"));
            let bytes = fs::read(&p).unwrap();
            row["source_path"] = json!(p);
            row["bytes"] = json!(bytes.len());
            row["sha256"] = json!(kimo_core::deps::sha256_hex(&bytes));
        }
        if finish {
            let p = fixture(&format!("chromatic_id_partitions/back-{i}.exr"));
            let bytes = fs::read(&p).unwrap();
            frame["opaque_background"] =
                json!({"path":p,"bytes":bytes.len(),"sha256":kimo_core::deps::sha256_hex(&bytes)});
        }
    }
    q["groups"] = json!([
        {"name":"Props","matches":[{"plate":"Core","components":{"asset":"prop","material":"silver"}}]},
        {"name":"SpectralGlass","matches":[{"plate":"Veil","components":{"asset":"pane","material":"red_filter"}}]},
        {"name":"Hero","matches":[{"plate":"Flare","components":{"asset":"hero","material":"amber"}},
                                  {"plate":"Core","components":{"asset":"hero","material":"cyan"}}]}
    ]);
    q
}

#[test]
fn sdk_chromatic_id_partition_exact_namespaced_radiance_and_shared_joint_visibility() {
    let d = Dir::new();
    let out = d.path("partitioned");
    let q = chromatic_id_partition_args(&out, true);
    let r = call(CHROMATIC_ID_PARTITIONS, q.clone()).unwrap();
    let whole = d.path("whole-plate");
    let mut old = q;
    old.as_object_mut().unwrap().remove("groups");
    old["output_dir"] = json!(whole);
    call(CHROMATIC_CONTRIBUTIONS, old).unwrap();
    assert_eq!(
        r["package"]["manifest"]["partition_labels"],
        json!(["Hero", "Props", "SpectralGlass", "other"])
    );
    for i in 0..2 {
        let name = format!("frame_{:08}.exr", 1001 + i);
        let (a, flags) = named_flat_planes(&out.join(&name), 8, 2, 0);
        let (b, _) = named_flat_planes(&whole.join(&name), 8, 2, 0);
        assert_eq!(a.len(), 35);
        for (name, v) in &a {
            assert_eq!(
                flags[name],
                u8::from(name.starts_with("abs.") || name.starts_with("ray."))
            );
            if name.starts_with("ray.") || name.starts_with("joint.") {
                assert_eq!(
                    v.iter().map(|f| f.to_bits()).collect::<Vec<_>>(),
                    b[name].iter().map(|f| f.to_bits()).collect::<Vec<_>>()
                );
            }
        }
        assert_eq!(
            fs::read(out.join("beauty").join(&name)).unwrap(),
            fs::read(whole.join("beauty").join(&name)).unwrap()
        );
        let at = |n: usize| (n + 8 - i) % 8;
        // Two different full words across separate reviewed dictionaries
        // identify the same requested material group: tiny red residual survives.
        assert_eq!(a["rad.Hero.R"][at(0)], 1.);
        // Same numeric UINT64 word as selected Core hero belongs to *different*
        // Flare material. It is other and fully hides the selected far hero.
        assert_eq!(a["rad.Hero.R"][at(3)], 0.);
        assert_eq!(a["rad.other.R"][at(3)], 0.125);
        // Core silver differs only in high word from Core cyan hero.
        assert_eq!(a["rad.Props.R"][at(7)], 0.125);
        assert_eq!(a["rad.Hero.R"][at(7)], 0.);
        assert_eq!(a["rad.SpectralGlass.R"][at(2)], 0.);
        assert_eq!(a["abs.SpectralGlass.R"][at(2)], 1. / 3.);
        // Signed HDR cancellation across groups requires direct joint output.
        assert_eq!(a["rad.Hero.R"][at(5)] + a["rad.other.R"][at(5)], 0.);
        assert_eq!(a["joint.R"][at(5)], 1.);
        for c in ["R", "G", "B", "A"] {
            for p in 0..16 {
                let mass = ["Hero", "Props", "SpectralGlass", "other"]
                    .iter()
                    .fold(f64::from(a[&format!("ray.T{c}")][p]), |sum, n| {
                        sum + f64::from(a[&format!("abs.{n}.{c}")][p])
                    });
                assert!((mass - 1.).abs() < 2e-7);
            }
        }
        let report = &r["proof"]["frames"][i];
        let actual = report["partition_sample_counts"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_u64().unwrap())
            .sum::<u64>();
        assert_eq!(
            actual,
            report["sources"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v["declared_original_samples"].as_u64().unwrap())
                .sum::<u64>()
        );
    }
}

#[test]
fn chromatic_id_partitions_reject_duplicate_unknown_and_partial_memberships_transactionally() {
    let d = Dir::new();
    let out = d.path("good");
    let q = chromatic_id_partition_args(&out, true);
    call(CHROMATIC_ID_PARTITIONS, q.clone()).unwrap();
    let prior = fs::read(out.join("manifest.json")).unwrap();
    assert!(call(CHROMATIC_ID_PARTITIONS, q).is_err());
    let bad = d.path("bad");
    for n in 0..5 {
        let mut q = chromatic_id_partition_args(&bad, true);
        match n {
            0 => {
                let m = q["groups"][0]["matches"][0].clone();
                q["groups"][1]["matches"].as_array_mut().unwrap().push(m);
            }
            1 => q["groups"][1]["name"] = json!("Other"),
            2 => q["groups"][1]["matches"][0]["plate"] = json!("not_a_plate"),
            3 => q["groups"][1]["matches"][0]["components"] = json!({"asset":"pane"}),
            _ => q["groups"][1]["matches"][0]["components"]["material"] = json!("missing"),
        }
        let e = call(CHROMATIC_ID_PARTITIONS, q).unwrap_err();
        assert!(
            e.contains(
                [
                    "disjoint",
                    "reserved other",
                    "known plate",
                    "every exact component",
                    "absent from IDManifest"
                ][n]
            ),
            "{e}"
        );
        assert!(!bad.exists());
        assert_eq!(fs::read_dir(&d.0).unwrap().count(), 1);
    }
    assert_eq!(fs::read(out.join("manifest.json")).unwrap(), prior);
}

const CHROMATIC_RECORDED_LIGHTS: &str = "reweight_verified_chromatic_deep_light_group_sequence";
fn recorded_light_fixture(name: &str) -> PathBuf {
    fixture(&format!("chromatic_light_group_shot/{name}"))
}
fn recorded_light_args(out: &Path, names: &[&str]) -> Value {
    let mut q = object_shot_args(
        out,
        &names
            .iter()
            .map(|n| recorded_light_fixture(n))
            .collect::<Vec<_>>(),
    );
    q["width"] = json!(8);
    q["height"] = json!(2);
    q["association"] = json!("component_associated_scene_linear");
    q["selection"] = json!([{"asset":"hero","material":"red"}]);
    q["additive_group_contract"] =
        json!("reviewed_disjoint_component_associated_contributions_in_beauty");
    q["groups"] = json!([
        {"name":"key","gain_rgb":[0.,1.5,f64::from_bits(1)]},
        {"name":"fill","gain_rgb":[0.,0.5,1.]},
        {"name":"rim","gain_rgb":[1.,1.,1.]}
    ]);
    q["compression"] = json!("none");
    q
}
#[test]
fn sdk_chromatic_recorded_light_groups_preserve_original_ids_opacity_and_unselected_native_aovs() {
    let d = Dir::new();
    let dst = d.path("edited");
    let q = recorded_light_args(&dst, &["light-0.exr", "light-1.exr"]);
    let r = call(CHROMATIC_RECORDED_LIGHTS, q.clone()).unwrap();
    assert_eq!(
        r["proof"]["model"],
        "reviewed_selected_native_chromatic_deep_light_groups_v1"
    );
    let (ch, orig) = native_scan(&recorded_light_fixture("light-0.exr"), 8, 2);
    let (edited_ch, edited) = native_scan(&dst.join("frame_00001001.exr"), 8, 2);
    assert_eq!(ch, edited_ch);
    let at = |n: &str| ch.iter().position(|c| c.name == n).unwrap();
    // Exact cross-light cancellation: original small residual survives
    // removal of the actual positive/negative F32 MAX source terms.
    assert_eq!(edited[0][0][at("R")], 1.0f32.to_bits());
    assert_eq!(edited[0][0][at("key.R")], 0f32.to_bits());
    assert_eq!(edited[0][0][at("fill.R")], 0f32.to_bits());
    let mut modified = 0;
    for (a, b) in orig.iter().zip(&edited) {
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(b) {
            let picked = x[at("objectid0")] == 0xffffffff && x[at("objectid1")] == 0x80000001;
            for (i, c) in ch.iter().enumerate() {
                if !picked
                    || !matches!(
                        c.name.as_str(),
                        "R" | "G" | "B" | "fill.R" | "fill.G" | "key.R" | "key.G" | "key.B"
                    )
                {
                    assert_eq!(x[i], y[i], "untouched native {}", c.name);
                }
                modified += usize::from(x[i] != y[i]);
            }
        }
    }
    assert!(modified > 0);
    for frame in r["proof"]["frames"].as_array().unwrap() {
        assert_eq!(frame["expected_edited_raw"], frame["reopened_edited_raw"]);
        for k in [
            "unselected_rgb_bytes_sha256",
            "unselected_group_rgb_bytes_sha256",
            "pixel_sample_counts_u32le_sha256",
        ] {
            assert_eq!(frame["original_raw"][k], frame["reopened_edited_raw"][k]);
        }
    }
    let unity = d.path("unity");
    let mut cfg = q;
    cfg["output_dir"] = json!(unity);
    for g in cfg["groups"].as_array_mut().unwrap() {
        g["gain_rgb"] = json!([1., 1., 1.]);
    }
    let u = call(CHROMATIC_RECORDED_LIGHTS, cfg).unwrap();
    for frame in u["proof"]["frames"].as_array().unwrap() {
        assert_eq!(frame["original_raw"], frame["reopened_edited_raw"]);
    }
}
#[test]
fn chromatic_recorded_light_delivery_refusals_never_publish_partial_shots() {
    let d = Dir::new();
    let keep = d.path("keep");
    let cfg = recorded_light_args(&keep, &["light-0.exr"]);
    call(CHROMATIC_RECORDED_LIGHTS, cfg.clone()).unwrap();
    let before = fs::read(keep.join("manifest.json")).unwrap();
    assert!(call(CHROMATIC_RECORDED_LIGHTS, cfg).is_err());
    let reject = d.path("reject");
    for (name, needle) in [
        ("overflow.exr", "finite FLOAT"),
        ("missing-group.exr", "exactly native"),
        ("local-alpha.exr", "exactly native"),
    ] {
        let mut c = recorded_light_args(&reject, &[name]);
        if name == "overflow.exr" {
            c["groups"][0]["gain_rgb"] = json!([2., 1., 1.]);
        }
        let e = call(CHROMATIC_RECORDED_LIGHTS, c).unwrap_err();
        assert!(e.contains(needle), "{e}");
        assert!(!reject.exists());
        assert_eq!(fs::read_dir(&d.0).unwrap().count(), 1);
    }
    assert_eq!(fs::read(keep.join("manifest.json")).unwrap(), before);
}

const CHROMATIC_DEPTH_BANDS: &str = "partition_verified_chromatic_deep_depth_sequence";
fn depth_band_fixture(name: &str) -> PathBuf {
    fixture(&format!("chromatic_depth_bands/{name}"))
}
fn chromatic_depth_partition_args(out: &Path, names: &[&str]) -> Value {
    let mut q = object_shot_args(
        out,
        &names
            .iter()
            .map(|n| depth_band_fixture(n))
            .collect::<Vec<_>>(),
    );
    q.as_object_mut().unwrap().remove("selection");
    q["width"] = json!(8);
    q["height"] = json!(2);
    q["association"] = json!("component_associated_scene_linear");
    q["cuts"] = json!([2.5, 4.5]);
    q["recorded_light_groups"] = json!(["key", "rim", "fill"]);
    q["additive_group_contract"] =
        json!("reviewed_disjoint_component_associated_contributions_in_beauty");
    q["compression"] = json!("none");
    q
}
#[test]
fn sdk_native_chromatic_depth_partition_retains_point_words_and_physically_scales_original_volume()
{
    let d = Dir::new();
    let out = d.path("bands");
    let result = call(
        CHROMATIC_DEPTH_BANDS,
        chromatic_depth_partition_args(&out, &["source-0.exr", "source-1.exr"]),
    )
    .unwrap();
    assert_eq!(result["proof"]["aggregate_original_samples"], 52);
    assert_eq!(result["proof"]["aggregate_fragment_samples"], 100);
    let (ch, orig) = native_scan(&depth_band_fixture("source-0.exr"), 8, 2);
    let at = |n: &str| ch.iter().position(|c| c.name == n).unwrap();
    let mut bands = Vec::new();
    for i in 0..3 {
        let (rc, pixels) = native_scan(&out.join(format!("band_{i:02}/frame_00001001.exr")), 8, 2);
        assert_eq!(rc, ch);
        // Actual native original word arrays; disjoint point boundaries
        // belong to the farther band, not both adjacent bands.
        assert_eq!(pixels[1], vec![orig[1][2 - i].clone()]);
        for p in &pixels {
            for s in p {
                let z = f32::from_bits(s[at("Z")]);
                let back = f32::from_bits(s[at("ZBack")]);
                assert!(z <= back && z >= [0., 2.5, 4.5][i]);
                if i < 2 {
                    if z == back {
                        assert!(z < [2.5, 4.5][i]);
                    } else {
                        assert!(back <= [2.5, 4.5][i]);
                    }
                }
            }
        }
        bands.push(pixels);
    }
    // z=1..7, first band ends at 2.5: retained length 1/4.
    // Original q=0.75; exact retained alpha is 1−sqrt(1/2).
    let v = &bands[0][0][0];
    let alpha = 1.0f64 - 0.5f64.sqrt();
    let ratio = alpha / 0.75;
    assert_eq!(v[at("AR")], (alpha as f32).to_bits());
    for n in ["R", "key.R", "fill.R", "rim.R"] {
        let value = f32::from_bits(orig[0][0][at(n)]);
        assert_eq!(v[at(n)], ((f64::from(value) * ratio) as f32).to_bits());
    }
    assert_eq!(v[at("objectid0")], orig[0][0][at("objectid0")]);
    assert_eq!(v[at("objectid1")], orig[0][0][at("objectid1")]);
    let info = &result["proof"]["frames"][0];
    assert_eq!(info["stats"]["split_originals"], 12);
    for b in info["bands"].as_array().unwrap() {
        assert_eq!(b["expected_raw"], b["reopened_raw"]);
    }
}
#[test]
fn chromatic_depth_partition_refuses_collapsed_alpha_and_unrepresentable_half_cuts_atomically() {
    let d = Dir::new();
    let out = d.path("good");
    let q = chromatic_depth_partition_args(&out, &["source-0.exr"]);
    call(CHROMATIC_DEPTH_BANDS, q.clone()).unwrap();
    let preserved = fs::read(out.join("manifest.json")).unwrap();
    assert!(call(CHROMATIC_DEPTH_BANDS, q).is_err());
    let reject = d.path("reject");
    for (fixture, cut, needle) in [
        ("tiny.exr", 2., "extinction rounds"),
        ("half.exr", 2.4999, "exactly representable in original HALF"),
    ] {
        let mut q = chromatic_depth_partition_args(&reject, &[fixture]);
        q["cuts"] = json!([cut]);
        let e = call(CHROMATIC_DEPTH_BANDS, q).unwrap_err();
        assert!(e.contains(needle), "{e}");
        assert!(!reject.exists());
    }
    let mut q = chromatic_depth_partition_args(&reject, &["source-0.exr"]);
    q["cuts"] = json!([2., 2. + 1e-10]);
    assert!(call(CHROMATIC_DEPTH_BANDS, q)
        .unwrap_err()
        .contains("strictly increasing"));
    assert!(!reject.exists());
    assert_eq!(fs::read(out.join("manifest.json")).unwrap(), preserved);
    assert_eq!(fs::read_dir(&d.0).unwrap().count(), 1);
}

const CHROMATIC_MULTIPART_SHOT: &str = "assemble_verified_chromatic_deep_multipart_sequence";
fn chromatic_multipart_shot_args(out: &Path, finish: bool) -> Value {
    let mut q = chromatic_shot_contribution_args(out, finish);
    for (i, frame) in q["frames"].as_array_mut().unwrap().iter_mut().enumerate() {
        for src in frame["sources"].as_array_mut().unwrap() {
            let n = src["plate"].as_str().unwrap();
            let p = fixture(&format!("chromatic_multipart_shot/{n}-{i}.exr"));
            let bytes = fs::read(&p).unwrap();
            src["source_path"] = json!(p);
            src["bytes"] = json!(bytes.len());
            src["sha256"] = json!(kimo_core::deps::sha256_hex(&bytes));
        }
        if finish {
            let p = fixture(&format!("chromatic_multipart_shot/back-{i}.exr"));
            let bytes = fs::read(&p).unwrap();
            frame["opaque_background"] =
                json!({"path":p,"bytes":bytes.len(),"sha256":kimo_core::deps::sha256_hex(&bytes)});
        }
    }
    q
}
fn chromatic_direct_multipart_args(out: &Path, packed: &Path, finish: bool) -> Value {
    let mut q = chromatic_multipart_shot_args(out, finish);
    for (i, frame) in q["frames"].as_array_mut().unwrap().iter_mut().enumerate() {
        let file = packed.join(format!("frame_{:08}.exr", 1001 + i));
        let bytes = fs::read(&file).unwrap();
        for src in frame["sources"].as_array_mut().unwrap() {
            let n = src["plate"].as_str().unwrap().to_string();
            let index = ["Core", "Flare", "Veil"]
                .iter()
                .position(|p| *p == n)
                .unwrap();
            src["source_path"] = json!(file);
            src["bytes"] = json!(bytes.len());
            src["sha256"] = json!(kimo_core::deps::sha256_hex(&bytes));
            src["source_part_index"] = json!(index);
            src["source_part_name"] = json!(n);
        }
    }
    q
}
#[test]
fn sdk_verified_chromatic_multipart_shot_exact_packed_output_and_direct_native_optical_consumption()
{
    let d = Dir::new();
    let packed = d.path("multipart");
    let q = chromatic_multipart_shot_args(&packed, false);
    let r = call(CHROMATIC_MULTIPART_SHOT, q).unwrap();
    assert_eq!(
        r["proof"]["model"],
        "reviewed_chromatic_native_multipart_turnover_v1"
    );
    let separate = d.path("separate");
    let shared = d.path("shared");
    call(
        CHROMATIC_CONTRIBUTIONS,
        chromatic_multipart_shot_args(&separate, true),
    )
    .unwrap();
    let s = call(
        CHROMATIC_CONTRIBUTIONS,
        chromatic_direct_multipart_args(&shared, &packed, true),
    )
    .unwrap();
    for i in 0..2 {
        let name = format!("frame_{:08}.exr", 1001 + i);
        let file = packed.join(&name);
        let bytes = fs::read(&file).unwrap();
        let flags = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        assert_eq!(flags & 0x1800, 0x1800);
        assert_eq!(multipart_tables(&bytes).0.len(), 3);
        for (j, n) in ["Core", "Flare", "Veil"].iter().enumerate() {
            let original =
                fs::read(fixture(&format!("chromatic_multipart_shot/{n}-{i}.exr"))).unwrap();
            assert_eq!(
                packed_deep_part_bytes(&original, 0),
                packed_deep_part_bytes(&bytes, j)
            );
            for key in [
                "channels",
                "type",
                "compression",
                "tiles",
                "idManifest",
                "kimoDeepChromatic",
                "kimoAlphaMode",
                "framesPerSecond",
                "kimoPlateFrame",
                "chromaticities",
            ] {
                assert_eq!(
                    part_header_value(&original, 0, key),
                    part_header_value(&bytes, j, key),
                    "{n}:{key}"
                );
            }
            assert_eq!(part_header_value(&bytes, j, "name"), Some(n.as_bytes()));
            let proof = &r["proof"]["frames"][i]["parts"][j];
            assert_eq!(proof["original_native"], proof["reopened_native"]);
            assert_eq!(proof["copied_original_packed"], proof["reopened_packed"]);
        }
        assert_eq!(
            fs::read(separate.join(&name)).unwrap(),
            fs::read(shared.join(&name)).unwrap()
        );
        assert_eq!(
            fs::read(separate.join("beauty").join(&name)).unwrap(),
            fs::read(shared.join("beauty").join(&name)).unwrap()
        );
        assert_eq!(
            s["proof"]["frames"][i]["unique_reviewed_deep_file_snapshots"],
            1
        );
        assert_eq!(
            s["proof"]["frames"][i]["shared_multipart_file_snapshots"],
            1
        );
    }
    let repacked = d.path("repacked");
    call(
        CHROMATIC_MULTIPART_SHOT,
        chromatic_direct_multipart_args(&repacked, &packed, false),
    )
    .unwrap();
    for i in 0..2 {
        let name = format!("frame_{:08}.exr", 1001 + i);
        assert_eq!(
            fs::read(packed.join(&name)).unwrap(),
            fs::read(repacked.join(&name)).unwrap()
        );
    }
}
#[test]
fn reviewed_chromatic_shared_multipart_rejects_duplicate_wrong_named_or_conflicting_part_requests()
{
    let d = Dir::new();
    let packed = d.path("packed");
    call(
        CHROMATIC_MULTIPART_SHOT,
        chromatic_multipart_shot_args(&packed, false),
    )
    .unwrap();
    let saved = fs::read(packed.join("manifest.json")).unwrap();
    let out = d.path("reject");
    for n in 0..4 {
        let mut q = chromatic_direct_multipart_args(&out, &packed, true);
        match n {
            0 => {
                let idx = q["frames"][0]["sources"][0]["source_part_index"].clone();
                q["frames"][0]["sources"][1]["source_part_index"] = idx;
            }
            1 => q["frames"][0]["sources"][1]["source_part_name"] = json!("incorrect-Part"),
            2 => {
                q["frames"][0]["sources"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("source_part_name");
            }
            _ => q["frames"][0]["sources"][0]["sha256"] = json!("0".repeat(64)),
        }
        let e = call(CHROMATIC_CONTRIBUTIONS, q).unwrap_err();
        assert!(
            e.contains(
                [
                    "disjoint original part",
                    "part name does not match",
                    "disjoint original part",
                    "same reviewed bytes/SHA"
                ][n]
            ),
            "{e}"
        );
        assert!(!out.exists());
        assert_eq!(fs::read_dir(&d.0).unwrap().count(), 1);
    }
    assert_eq!(fs::read(packed.join("manifest.json")).unwrap(), saved);
}

const CHROMATIC_AFFINE: &str = "render_verified_chromatic_deep_affine_transport_sequence";
const APPLY_CHROMATIC_AFFINE: &str = "apply_verified_chromatic_deep_affine_transport_sequence";
fn affine_target_background(i: usize) -> Value {
    let path = fixture(&format!("chromatic_affine_transport/ap1-{i}.exr"));
    let data = fs::read(&path).unwrap();
    json!({"path":path,"bytes":data.len(),"sha256":kimo_core::deps::sha256_hex(&data)})
}
fn chromatic_affine_args(out: &Path) -> Value {
    let mut q = chromatic_multipart_shot_args(out, false);
    q["target_gamut"] = json!(3);
    q["adaptation"] = json!("bradford");
    for (i, frame) in q["frames"].as_array_mut().unwrap().iter_mut().enumerate() {
        frame["opaque_background"] = affine_target_background(i);
    }
    q
}
fn chromatic_affine_apply_args(src: &Path, out: &Path) -> Value {
    json!({"source_package_dir":src,"manifest_sha256":kimo_core::deps::sha256_hex(&fs::read(src.join("manifest.json")).unwrap()),
        "provenance_sha256":kimo_core::deps::sha256_hex(&fs::read(src.join("provenance.json")).unwrap()),
        "output_dir":out,"frames":(0..2).map(|i|json!({"frame":1001+i,"opaque_background":affine_target_background(i)})).collect::<Vec<_>>()})
}
#[test]
fn native_chromatic_affine_full_target_matrix_and_sealed_reapply() {
    let d = Dir::new();
    let src = d.path("affine");
    let out = d.path("applied");
    let r = call(CHROMATIC_AFFINE, chromatic_affine_args(&src)).unwrap();
    assert_eq!(r["package"]["manifest"]["target_gamut"], 3);
    assert_eq!(
        r["package"]["manifest"]["profile"],
        "full_signed_affine_target_transport_not_picture_or_alpha"
    );
    let ap = call(
        APPLY_CHROMATIC_AFFINE,
        chromatic_affine_apply_args(&src, &out),
    )
    .unwrap();
    let mut colored = 0;
    for i in 0..2 {
        let f = format!("frame_{:08}.exr", 1001 + i);
        let (v, flags) = named_flat_planes(&src.join(&f), 8, 2, 0);
        assert_eq!(v.len(), 16);
        for n in ["transport.MRG", "transport.MGR", "source.TA"] {
            assert_eq!(flags[n], 1);
        }
        assert_eq!(flags["transport.LR"], 0);
        colored += v["transport.MRG"].iter().filter(|x| **x != 0.).count();
        let original = pixels(&fixture(&format!("chromatic_affine_transport/ap1-{i}.exr")));
        let direct = pixels(&src.join("beauty").join(&f));
        let reapplied = pixels(&out.join(&f));
        let err = ap["proof"]["frames"][i]["stored_affine_precision"]
            ["max_stored_application_error_bound_including_two_output_roundings"]
            .as_f64()
            .unwrap();
        for j in 0..16 {
            for k in 0..3 {
                assert!((f64::from(direct[j][k]) - f64::from(reapplied[j][k])).abs() <= err);
            }
            if ["source.TR", "source.TG", "source.TB"]
                .iter()
                .all(|n| v[*n][j] == 1.)
                && ["transport.LR", "transport.LG", "transport.LB"]
                    .iter()
                    .all(|n| v[*n][j] == 0.)
            {
                assert_eq!(direct[j].map(f32::to_bits), original[j].map(f32::to_bits));
                assert_eq!(
                    reapplied[j].map(f32::to_bits),
                    original[j].map(f32::to_bits)
                );
            }
        }
    }
    assert!(colored > 0);
    assert!(call(
        APPLY_CHROMATIC_AFFINE,
        chromatic_affine_apply_args(&src, &out)
    )
    .is_err());
}
#[test]
fn chromatic_affine_refuses_wrong_basis_stale_utility_and_wrong_target_background() {
    let d = Dir::new();
    let src = d.path("affine");
    let out = d.path("reject");
    call(CHROMATIC_AFFINE, chromatic_affine_args(&src)).unwrap();
    let saved = fs::read(src.join("manifest.json")).unwrap();
    let mut q = chromatic_affine_args(&out);
    q["gamut"] = json!(1);
    assert!(call(CHROMATIC_AFFINE, q)
        .unwrap_err()
        .contains("exact nominal"));
    let mut q = chromatic_affine_apply_args(&src, &out);
    q["manifest_sha256"] = json!("0".repeat(64));
    assert!(call(APPLY_CHROMATIC_AFFINE, q)
        .unwrap_err()
        .contains("manifest/provenance hash"));
    let mut q = chromatic_affine_apply_args(&src, &out);
    let b = fixture("chromatic_multipart_shot/back-0.exr");
    let bytes = fs::read(&b).unwrap();
    q["frames"][0]["opaque_background"] =
        json!({"path":b,"bytes":bytes.len(),"sha256":kimo_core::deps::sha256_hex(&bytes)});
    assert!(call(APPLY_CHROMATIC_AFFINE, q)
        .unwrap_err()
        .contains("color basis disagrees"));
    assert!(!out.exists());
    assert_eq!(fs::read(src.join("manifest.json")).unwrap(), saved);
}

const CHROMATIC_SHUTTER: &str = "render_verified_chromatic_deep_shutter_sequence";
fn shutter_args(
    out: &Path,
    open: usize,
    weights: &[u32],
    shared: bool,
    backing: bool,
    named: bool,
) -> Value {
    let rows=(0..2).map(|i|{
        let phases=(open..open+weights.len()).map(|j|{
            let srcs=["Veil","Flare","Core"].iter().map(|n|{
                let file=if shared{fixture(&format!("chromatic_deep_shutter/facility-{i}-{j}.exr"))}
                    else{fixture(&format!("chromatic_deep_shutter/{n}-{i}-{j}.exr"))};
                let b=fs::read(&file).unwrap();
                let mut r=json!({"plate":n,"source_path":file,"bytes":b.len(),"sha256":kimo_core::deps::sha256_hex(&b)});
                if shared{let index=["Veil","Core","Flare"].iter().position(|x|x==n).unwrap();r["source_part_index"]=json!(index);r["source_part_name"]=json!(n);}
                r
            }).collect::<Vec<_>>();
            let mut p=json!({"bin":j,"source_frame":3003+i*3+j,"sources":srcs});
            if backing{
                let file=fixture(&format!("chromatic_deep_shutter/back-{i}-{j}.exr"));let b=fs::read(&file).unwrap();
                p["opaque_background"]=json!({"path":file,"bytes":b.len(),"sha256":kimo_core::deps::sha256_hex(&b)});
            }
            p
        }).collect::<Vec<_>>();
        json!({"frame":1001+i,"phases":phases})
    }).collect::<Vec<_>>();
    let plates = ["Veil", "Flare", "Core"]
        .iter()
        .map(|n| {
            let role = if *n == "Veil" { "holdout" } else { "beauty" };
            json!({"name":n,"role":role,"id_channel":"objectid0","id_high_channel":"objectid1"})
        })
        .collect::<Vec<_>>();
    json!({"output_dir":out,"width":8,"height":2,"first_frame":1001,"rate":{"num":24000,"den":1001},
        "source_first_frame":3003,"source_rate":{"num":72000,"den":1001},"source_bins_per_frame":3,"shutter_open_bin":open,
        "shutter_close_bin":open+weights.len(),"exposure_response_weights":weights,"phase_model":"reviewed_held_source_bin_representatives","named_plate_ledgers":named,
        "gamut":0,"reference_white_nits":100.,"association":"component_associated_scene_linear","overlap_model":"homogeneous_optical_depth","coincident_points":"simultaneous_optical_samples",
        "plates":plates,"frames":rows})
}
#[test]
fn sdk_high_rate_native_deep_shutter_exact_rational_exposure_covariance_and_multipart() {
    let d = Dir::new();
    let out = d.path("uniform");
    let m = d.path("multipart");
    let cut = d.path("two-bins");
    let r = call(
        CHROMATIC_SHUTTER,
        shutter_args(&out, 0, &[1, 1, 1], false, true, true),
    )
    .unwrap();
    assert_eq!(
        r["package"]["manifest"]["source_rate"],
        json!({"num":72000,"den":1001})
    );
    assert_eq!(
        r["package"]["manifest"]["rate"],
        json!({"num":24000,"den":1001})
    );
    assert_eq!(r["package"]["manifest"]["exposure_response_sum"], 3);
    let (p, _) = named_flat_planes(&out.join("frame_00001001.exr"), 8, 2, 0);
    assert_eq!(p["exposure.LR"][0].to_bits(), (1f32 / 3.).to_bits());
    assert_eq!(p["exposure.LG"][0].to_bits(), (-1f32 / 3.).to_bits());
    assert_eq!(p["exposure.TR"][6].to_bits(), (1f32 / 3.).to_bits());
    assert_eq!(p["exposure.TA"][7], 0.);
    assert_eq!(p["exposure.TR"][7], 1.);
    let picture = pixels(&out.join("beauty/frame_00001001.exr"));
    assert_eq!(picture[0][0].to_bits(), (1f32 / 3.).to_bits());
    assert_eq!(picture[1][0].to_bits(), (1f32 / 6.).to_bits());
    assert_eq!(
        picture[4].map(f32::to_bits),
        [-0f32, 0.125, -0., 1.].map(f32::to_bits)
    );
    call(
        CHROMATIC_SHUTTER,
        shutter_args(&cut, 1, &[1, 1], false, true, true),
    )
    .unwrap();
    assert_eq!(pixels(&cut.join("beauty/frame_00001001.exr"))[1][0], 0.125);
    call(
        CHROMATIC_SHUTTER,
        shutter_args(&m, 0, &[1, 1, 1], true, true, true),
    )
    .unwrap();
    for i in 0..2 {
        let f = format!("frame_{:08}.exr", 1001 + i);
        assert_eq!(
            fs::read(out.join(&f)).unwrap(),
            fs::read(m.join(&f)).unwrap()
        );
        assert_eq!(
            fs::read(out.join("beauty").join(&f)).unwrap(),
            fs::read(m.join("beauty").join(&f)).unwrap()
        );
    }
}
#[test]
fn reviewed_native_deep_shutter_refuses_cross_time_reuse_wrong_source_clock_and_response() {
    let d = Dir::new();
    let out = d.path("accepted");
    let bad = d.path("reject");
    call(
        CHROMATIC_SHUTTER,
        shutter_args(&out, 0, &[1, 1, 1], false, false, false),
    )
    .unwrap();
    assert!(!out.join("beauty").exists());
    let old = fs::read(out.join("manifest.json")).unwrap();
    let mut q = shutter_args(&bad, 0, &[1, 1, 1], false, true, true);
    q["frames"][0]["phases"][1]["sources"][0] = q["frames"][0]["phases"][0]["sources"][0].clone();
    assert!(call(CHROMATIC_SHUTTER, q)
        .unwrap_err()
        .contains("reused across time"));
    let mut q = shutter_args(&bad, 0, &[1, 1, 1], false, true, true);
    q["frames"][0]["phases"][2]["source_frame"] = json!(3003);
    assert!(call(CHROMATIC_SHUTTER, q)
        .unwrap_err()
        .contains("phase bin clock mismatch"));
    let mut q = shutter_args(&bad, 0, &[1, 1, 1], false, true, true);
    q["source_rate"] = json!({"num":144000,"den":2002});
    assert!(call(CHROMATIC_SHUTTER, q)
        .unwrap_err()
        .contains("exact reduced integer multiple"));
    let q = shutter_args(&bad, 0, &[1, 0, 1], false, true, true);
    assert!(call(CHROMATIC_SHUTTER, q)
        .unwrap_err()
        .contains("positive bounded integer response"));
    assert!(!bad.exists());
    assert_eq!(fs::read(out.join("manifest.json")).unwrap(), old);
}

const DEEP_LIGHT_SPACE_SHADOW: &str = "transfer_verified_chromatic_deep_shadow_sequence";
fn shadow_args(out: &Path) -> Value {
    let frames=(0..2).map(|i|{
        let p=fixture(&format!("light_space_shadow/receiver-{i}.exr"));let m=fixture(&format!("light_space_shadow/map-{i}.exr"));
        let b=fs::read(&p).unwrap();let mb=fs::read(&m).unwrap();
        json!({"frame":1001+i,"source_path":p,"bytes":b.len(),"sha256":kimo_core::deps::sha256_hex(&b),
            "shadow_map":{"source_path":m,"bytes":mb.len(),"sha256":kimo_core::deps::sha256_hex(&mb)}})
    }).collect::<Vec<_>>();
    let projection=kimo_core::deps::sha256_hex(b"controlled independently calibrated orthographic directional source texel center and positive scene unit depth");
    json!({"output_dir":out,"width":8,"height":2,"first_frame":1001,"rate":{"num":24000,"den":1001},
        "gamut":0,"reference_white_nits":100.,"association":"component_associated_scene_linear","overlap_model":"homogeneous_optical_depth","coincident_points":"simultaneous_optical_samples",
        "id_channel":"objectid0","id_high_channel":"objectid1","selection":[{"asset":"hero","material":"red"}],
        "shadow_width":4,"shadow_height":4,"light_projection_id":projection,"light_depth_units":"scene_units","light_ray_model":"orthographic_directional_texel_center_dyadic_65536_v1",
        "direct_light_group":"key","recorded_light_groups":["fill","key"],"direct_light_contract":"reviewed_unshadowed_selected_direct_light_group_in_beauty",
        "compression":"none","frames":frames})
}
#[test]
fn sdk_native_deep_light_space_shadow_transfer_exact_hdr_optical_words_and_unmodified_receiver() {
    let d = Dir::new();
    let out = d.path("shadow");
    let r = call(DEEP_LIGHT_SPACE_SHADOW, shadow_args(&out)).unwrap();
    assert_eq!(
        r["proof"]["model"],
        "reviewed_native_deep_light_space_shadow_transfer_v1"
    );
    let original = fixture("light_space_shadow/receiver-0.exr");
    let dst = out.join("frame_00001001.exr");
    let (ch, before) = native_scan(&original, 8, 2);
    let (nach, after) = native_scan(&dst, 8, 2);
    assert_eq!(ch, nach);
    let slot = |n: &str| ch.iter().position(|v| v.name == n).unwrap();
    assert_eq!(f32::from_bits(after[0][0][slot("R")]), 0.);
    assert_eq!(f32::from_bits(after[0][0][slot("key.R")]), 2f32.powi(75));
    assert_eq!(f32::from_bits(after[1][0][slot("R")]), 8.);
    assert_eq!(f32::from_bits(after[1][0][slot("key.R")]), 8.);
    assert_eq!(after[2][0][slot("R")], 0x8000_0000);
    for (pa, pb) in before.iter().zip(&after) {
        assert_eq!(pa.len(), pb.len());
        for (a, b) in pa.iter().zip(pb) {
            for (k, n) in ch.iter().enumerate() {
                if !["R", "G", "B", "key.R", "key.G", "key.B"].contains(&n.name.as_str()) {
                    assert_eq!(a[k], b[k], "{}", n.name);
                }
            }
        }
    }
    assert_eq!(
        r["proof"]["frames"][0]["expected_edited_raw"],
        r["proof"]["frames"][0]["reopened_edited_raw"]
    );
    let raw = fs::read(&dst).unwrap();
    let (at, n) = attr(&raw, "kimoLightSpaceRole");
    assert_eq!(&raw[at..at + n], b"shadow_applied_direct_light_receiver");
}
#[test]
fn native_deep_shadow_refuses_wrong_projection_group_reuse_and_already_applied() {
    let d = Dir::new();
    let out = d.path("shadow");
    let bad = d.path("reject");
    call(DEEP_LIGHT_SPACE_SHADOW, shadow_args(&out)).unwrap();
    let old = fs::read(out.join("manifest.json")).unwrap();
    let mut q = shadow_args(&bad);
    q["light_projection_id"] = json!("0".repeat(64));
    assert!(call(DEEP_LIGHT_SPACE_SHADOW, q)
        .unwrap_err()
        .contains("projection/units/role/group contract mismatch"));
    let mut q = shadow_args(&bad);
    q["direct_light_group"] = json!("fill");
    assert!(call(DEEP_LIGHT_SPACE_SHADOW, q)
        .unwrap_err()
        .contains("projection/units/role/group contract mismatch"));
    let mut q = shadow_args(&bad);
    q["frames"][1]["shadow_map"] = q["frames"][0]["shadow_map"].clone();
    assert!(call(DEEP_LIGHT_SPACE_SHADOW, q)
        .unwrap_err()
        .contains("path reused across roles or frames"));
    let mut q = shadow_args(&bad);
    for i in 0..2 {
        let path = out.join(format!("frame_{:08}.exr", 1001 + i));
        let bytes = fs::read(&path).unwrap();
        q["frames"][i]["source_path"] = json!(path);
        q["frames"][i]["bytes"] = json!(bytes.len());
        q["frames"][i]["sha256"] = json!(kimo_core::deps::sha256_hex(&bytes));
    }
    assert!(call(DEEP_LIGHT_SPACE_SHADOW, q)
        .unwrap_err()
        .contains("projection/units/role/group contract mismatch"));
    assert!(!bad.exists());
    assert_eq!(fs::read(out.join("manifest.json")).unwrap(), old);
}

const DEEP_ASSET_PATCH: &str = "replace_verified_chromatic_deep_object_sequence";
fn asset_patch_args(out: &Path) -> Value {
    let frames=(0..3).map(|i|{
        let base=fixture(&format!("asset_patch/base-{i}.exr"));let donor=fixture(&format!("asset_patch/donor-{i}.exr"));
        let b=fs::read(&base).unwrap();let d=fs::read(&donor).unwrap();
        let projection=kimo_core::deps::sha256_hex(format!("independently reviewed camera projection and depth calibration frame {}",1001+i).as_bytes());
        json!({"frame":1001+i,"source_path":base,"bytes":b.len(),"sha256":kimo_core::deps::sha256_hex(&b),"camera_projection_id":projection,
            "replacement":{"source_path":donor,"bytes":d.len(),"sha256":kimo_core::deps::sha256_hex(&d)}})
    }).collect::<Vec<_>>();
    json!({"output_dir":out,"width":8,"height":3,"first_frame":1001,"rate":{"num":24000,"den":1001},
        "gamut":0,"reference_white_nits":100.,"association":"component_associated_scene_linear","overlap_model":"homogeneous_optical_depth","coincident_points":"simultaneous_optical_samples",
        "id_channel":"objectid0","id_high_channel":"objectid1","selection":[{"asset":"hero","material":"red"},{"asset":"wake","material":"foam"}],
        "native_aov_channels":["aux.half","aux.float","aux.word"],"camera_depth_units":"scene_units","replacement_contract":"reviewed_unculled_independent_native_camera_samples","compression":"none","frames":frames})
}
#[test]
fn sdk_native_deep_asset_patch_preserves_every_original_base_survivor_and_donor_word() {
    let d = Dir::new();
    let out = d.path("patch");
    let r = call(DEEP_ASSET_PATCH, asset_patch_args(&out)).unwrap();
    assert_eq!(
        r["proof"]["model"],
        "reviewed_selective_native_chromatic_deep_render_patch_v1"
    );
    let normalized = d.path("donor-scan.exr");
    call("extract_deep_channels",json!({"source_path":fixture("asset_patch/donor-0.exr"),"path":normalized,"compression":"none"})).unwrap();
    let (ch, base) = native_scan(&fixture("asset_patch/base-0.exr"), 8, 3);
    let (dc, donor) = native_scan(&normalized, 8, 3);
    let (oc, output) = native_scan(&out.join("frame_00001001.exr"), 8, 3);
    assert_eq!(ch, dc);
    assert_eq!(ch, oc);
    let slot = |name: &str| ch.iter().position(|c| c.name == name).unwrap();
    let selected = |rec: &Vec<u32>| {
        let id = u64::from(rec[slot("objectid0")]) | (u64::from(rec[slot("objectid1")]) << 32);
        [0x8000_0001_ffff_ffff, 0x7000_0001_abcd_ef01].contains(&id)
    };
    for ((b, d), o) in base.iter().zip(&donor).zip(&output) {
        let want = b
            .iter()
            .filter(|r| !selected(r))
            .cloned()
            .chain(d.iter().cloned())
            .collect::<Vec<_>>();
        assert_eq!(&want, o);
        assert!(d.iter().all(selected));
    }
    assert_eq!(output[0].len(), 1);
    assert_eq!(f32::from_bits(output[0][0][slot("R")]), 0.25);
    assert_eq!(output[1].len(), 1);
    assert!(selected(&output[1][0]));
    assert!(output[7].is_empty());
    assert_eq!(
        r["proof"]["frames"][2]["replacement_original_raw"]["sample_records"],
        0
    );
    for i in 0..3 {
        let p = &r["proof"]["frames"][i];
        assert_eq!(p["expected_output_raw"], p["reopened_output_raw"]);
        assert_eq!(
            p["base_retained_original_raw"],
            p["reopened_retained_base_raw"]
        );
        assert_eq!(
            p["replacement_original_raw"],
            p["reopened_inserted_donor_raw"]
        );
        let raw = fs::read(out.join(format!("frame_{:08}.exr", 1001 + i))).unwrap();
        assert!(!raw
            .windows(b"deepImageState\0".len())
            .any(|w| w == b"deepImageState\0"));
        let (at, n) = attr(&raw, "kimoDeepPatchSourceRole");
        assert_eq!(&raw[at..at + n], b"verified_selective_native_camera_scene");
    }
}
#[test]
fn native_deep_asset_patch_refuses_invalid_selection_camera_original_role_and_source_reuse() {
    let d = Dir::new();
    let out = d.path("patch");
    let bad = d.path("reject");
    call(DEEP_ASSET_PATCH, asset_patch_args(&out)).unwrap();
    let prior = fs::read(out.join("manifest.json")).unwrap();
    let mut q = asset_patch_args(&bad);
    q["frames"][0]["camera_projection_id"] = json!("0".repeat(64));
    assert!(call(DEEP_ASSET_PATCH, q)
        .unwrap_err()
        .contains("camera projection/depth units"));
    let mut q = asset_patch_args(&bad);
    q["selection"] = json!([{"asset":"hero","material":"red"}]);
    assert!(call(DEEP_ASSET_PATCH, q)
        .unwrap_err()
        .contains("full selected identity contract"));
    let mut q = asset_patch_args(&bad);
    q["frames"][1]["replacement"] = q["frames"][0]["replacement"].clone();
    assert!(call(DEEP_ASSET_PATCH, q)
        .unwrap_err()
        .contains("path reused across roles or frames"));
    let mut q = asset_patch_args(&bad);
    let p = out.join("frame_00001001.exr");
    let bytes = fs::read(&p).unwrap();
    q["frames"][0]["source_path"] = json!(p);
    q["frames"][0]["bytes"] = json!(bytes.len());
    q["frames"][0]["sha256"] = json!(kimo_core::deps::sha256_hex(&bytes));
    assert!(call(DEEP_ASSET_PATCH, q)
        .unwrap_err()
        .contains("original unculled base must not claim"));
    assert!(!bad.exists());
    assert_eq!(fs::read(out.join("manifest.json")).unwrap(), prior);
}

const DEEP_DIFFUSE_TEXTURE: &str = "replace_verified_chromatic_deep_diffuse_texture_sequence";
fn diffuse_texture_args(out: &Path) -> Value {
    let frames=(0..2).map(|i|{
        let p=fixture(&format!("diffuse_texture/receiver-{i}.exr"));
        let bytes=fs::read(&p).unwrap();
        json!({"frame":1001+i,"source_path":p,"bytes":bytes.len(),"sha256":kimo_core::deps::sha256_hex(&bytes)})
    }).collect::<Vec<_>>();
    let t = fixture("diffuse_texture/texture.exr");
    let bytes = fs::read(&t).unwrap();
    let chart = kimo_core::deps::sha256_hex(
        b"reviewed original independent renderer material chart texel-center calibration",
    );
    json!({"output_dir":out,"width":8,"height":3,"first_frame":1001,"rate":{"num":24000,"den":1001},
        "gamut":0,"reference_white_nits":100.,"association":"component_associated_scene_linear","overlap_model":"homogeneous_optical_depth","coincident_points":"simultaneous_optical_samples",
        "id_channel":"objectid0","id_high_channel":"objectid1","selection":[{"asset":"hero","material":"red"}],
        "uv_chart_id":chart,"uv_coordinate_model":"explicit_texel_center_dyadic_65536_v1","diffuse_contract":"reviewed_diagonal_independent_component_diffuse_in_beauty","native_aov_channels":["aux.word","fill.R","fill.G","fill.B"],
        "texture":{"source_path":t,"bytes":bytes.len(),"sha256":kimo_core::deps::sha256_hex(&bytes),"width":4,"height":4},"compression":"none","frames":frames})
}
#[test]
fn sdk_native_deep_diffuse_texture_preserves_original_material_and_optics_with_exact_hdr() {
    let d = Dir::new();
    let out = d.path("retexture");
    let r = call(DEEP_DIFFUSE_TEXTURE, diffuse_texture_args(&out)).unwrap();
    assert_eq!(
        r["proof"]["model"],
        "reviewed_native_deep_uv_diffuse_texture_v1"
    );
    let (ch, original) = native_scan(&fixture("diffuse_texture/receiver-0.exr"), 8, 3);
    let (nc, got) = native_scan(&out.join("frame_00001001.exr"), 8, 3);
    assert_eq!(ch, nc);
    let slot = |name: &str| ch.iter().position(|v| v.name == name).unwrap();
    assert_eq!(f32::from_bits(got[0][0][slot("R")]), 8.);
    assert_eq!(f32::from_bits(got[0][0][slot("material.diffuse.R")]), 8.);
    assert_eq!(f32::from_bits(got[1][0][slot("R")]), 0.);
    assert_eq!(f32::from_bits(got[1][0][slot("material.diffuse.R")]), 1.);
    assert_eq!(f32::from_bits(got[2][0][slot("R")]), 2f32.powi(50));
    assert_eq!(f32::from_bits(got[2][0][slot("material.albedo.R")]), 0.5);
    assert_eq!(f32::from_bits(got[3][0][slot("R")]), 2f32.powi(-60));
    assert_eq!(got[3][0][slot("G")], 0x8000_0000);
    for (a, b) in original.iter().zip(&got) {
        assert_eq!(a.len(), b.len());
        for (old, new) in a.iter().zip(b) {
            let id = u64::from(old[slot("objectid0")]) | (u64::from(old[slot("objectid1")]) << 32);
            for (i, n) in ch.iter().enumerate() {
                if id != 0x8000_0001_ffff_ffff
                    || ![
                        "R",
                        "G",
                        "B",
                        "material.albedo.R",
                        "material.albedo.G",
                        "material.albedo.B",
                        "material.diffuse.R",
                        "material.diffuse.G",
                        "material.diffuse.B",
                    ]
                    .contains(&n.name.as_str())
                {
                    assert_eq!(old[i], new[i], "native unrelated {}", n.name);
                }
            }
        }
    }
    for i in 0..2 {
        let p = &r["proof"]["frames"][i];
        assert_eq!(p["expected_edited_raw"], p["reopened_edited_raw"]);
        assert_eq!(
            p["original_raw"]["unselected_native_planes_sha256"],
            p["reopened_edited_raw"]["unselected_native_planes_sha256"]
        );
    }
    let raw = fs::read(out.join("frame_00001001.exr")).unwrap();
    let (at, n) = attr(&raw, "kimoDeepMaterialRole");
    assert_eq!(&raw[at..at + n], b"retextured_diffuse_material_receiver");
}
#[test]
fn native_deep_diffuse_texture_refuses_wrong_chart_selection_reuse_and_applied_role() {
    let d = Dir::new();
    let out = d.path("retexture");
    let bad = d.path("reject");
    call(DEEP_DIFFUSE_TEXTURE, diffuse_texture_args(&out)).unwrap();
    let old = fs::read(out.join("manifest.json")).unwrap();
    let mut q = diffuse_texture_args(&bad);
    q["uv_chart_id"] = json!("0".repeat(64));
    assert!(call(DEEP_DIFFUSE_TEXTURE, q)
        .unwrap_err()
        .contains("static texture role/UV chart"));
    let mut q = diffuse_texture_args(&bad);
    q["selection"] = json!([{"asset":"foreground","material":"glass"}]);
    assert!(call(DEEP_DIFFUSE_TEXTURE, q)
        .unwrap_err()
        .contains("full selected identity"));
    let mut q = diffuse_texture_args(&bad);
    q["frames"][1]["source_path"] = q["frames"][0]["source_path"].clone();
    assert!(call(DEEP_DIFFUSE_TEXTURE, q)
        .unwrap_err()
        .contains("distinct absolute original EXR paths"));
    let mut q = diffuse_texture_args(&bad);
    let src = out.join("frame_00001001.exr");
    let b = fs::read(&src).unwrap();
    q["frames"][0]["source_path"] = json!(src);
    q["frames"][0]["bytes"] = json!(b.len());
    q["frames"][0]["sha256"] = json!(kimo_core::deps::sha256_hex(&b));
    assert!(call(DEEP_DIFFUSE_TEXTURE, q)
        .unwrap_err()
        .contains("original independent material role"));
    assert!(!bad.exists());
    assert_eq!(fs::read(out.join("manifest.json")).unwrap(), old);
}

const DEEP_SPATIAL_COVERAGE: &str = "render_verified_chromatic_deep_spatial_coverage_sequence";
fn spatial_coverage_args(out: &Path, back: bool) -> Value {
    let frames=(0..2).map(|i|{
        let sources=["Core","Flare","Veil"].into_iter().map(|n|{
            let p=fixture(&format!("spatial_coverage/{n}-{i}.exr"));let bytes=fs::read(&p).unwrap();
            json!({"plate":n,"source_path":p,"bytes":bytes.len(),"sha256":kimo_core::deps::sha256_hex(&bytes)})
        }).collect::<Vec<_>>();
        let grid=kimo_core::deps::sha256_hex(format!("independently reviewed actual 4x4 camera projection grid {}",1001+i).as_bytes());
        let mut v=json!({"frame":1001+i,"camera_sample_grid_id":grid,"sources":sources});
        if back {
            let p=fixture(&format!("spatial_coverage/back-{i}.exr"));let bytes=fs::read(&p).unwrap();
            v["opaque_background"]=json!({"path":p,"bytes":bytes.len(),"sha256":kimo_core::deps::sha256_hex(&bytes)});
        }v
    }).collect::<Vec<_>>();
    let plates=["Core","Flare","Veil"].into_iter().map(|n|json!({"name":n,"role":if n=="Veil"{"holdout"}else{"beauty"},"id_channel":"objectid0","id_high_channel":"objectid1"})).collect::<Vec<_>>();
    json!({"output_dir":out,"width":8,"height":2,"first_frame":1001,"rate":{"num":24000,"den":1001},
        "gamut":0,"reference_white_nits":100.,"association":"component_associated_scene_linear","overlap_model":"homogeneous_optical_depth","coincident_points":"simultaneous_optical_samples",
        "spatial_grid_model":"renderer_4x4_equal_texel_center_row_major_v1","coverage_contract":"reviewed_unaveraged_constant_optics_on_native_mask_lanes","plates":plates,"frames":frames})
}
#[test]
fn sdk_native_deep_spatial_coverage_resolves_correlated_masks_hdr_and_same_lane_backing() {
    let d = Dir::new();
    let out = d.path("spatial");
    let utility = d.path("utility");
    let r = call(DEEP_SPATIAL_COVERAGE, spatial_coverage_args(&out, true)).unwrap();
    assert_eq!(
        r["proof"]["model"],
        "reviewed_native_chromatic_deep_correlated_micro_ray_v1"
    );
    let (p, _) = named_flat_planes(&out.join("frame_00001001.exr"), 8, 2, 0);
    assert_eq!(p["spatial.TR"][0], 0.5);
    assert_eq!(p["spatial.TR"][1], 0.);
    assert_eq!(p["spatial.LR"][3].to_bits(), (1f32 / 16.).to_bits());
    assert_eq!(p["spatial.LG"][3].to_bits(), (-0.5f32 / 16.).to_bits());
    let pic = pixels(&out.join("beauty/frame_00001001.exr"));
    assert_eq!(pic[0][0], 0.625);
    assert_eq!(pic[1], [0.5, 0.5, 0., 1.]);
    assert_eq!(
        pic[5].map(f32::to_bits),
        [-0., 0.25, -0., 1.].map(f32::to_bits)
    );
    for i in 0..2 {
        let row = &r["proof"]["frames"][i];
        assert_eq!(row["stats"]["micro_rays"], 256);
        let visits = row["stats"]["lane_point_records"].as_u64().unwrap()
            + row["stats"]["lane_volume_records"].as_u64().unwrap();
        assert_eq!(row["stats"]["active_mask_lane_records"], visits);
        for s in row["sources"].as_array().unwrap() {
            assert!(
                s["consumed_original_raw"]["native_planes_sha256"]["coverage.mask"]
                    .as_str()
                    .is_some()
            );
        }
    }
    call(
        DEEP_SPATIAL_COVERAGE,
        spatial_coverage_args(&utility, false),
    )
    .unwrap();
    assert!(!utility.join("beauty").exists());
    for i in 0..2 {
        let f = format!("frame_{:08}.exr", 1001 + i);
        assert_eq!(
            fs::read(out.join(&f)).unwrap(),
            fs::read(utility.join(&f)).unwrap()
        );
    }
}
#[test]
fn native_deep_spatial_coverage_refuses_unknown_mask_lanes_wrong_grid_and_cross_frame_reuse() {
    let d = Dir::new();
    let out = d.path("spatial");
    let bad = d.path("reject");
    call(DEEP_SPATIAL_COVERAGE, spatial_coverage_args(&out, true)).unwrap();
    let prior = fs::read(out.join("manifest.json")).unwrap();
    let mut q = spatial_coverage_args(&bad, true);
    q["frames"][0]["camera_sample_grid_id"] = json!("0".repeat(64));
    assert!(call(DEEP_SPATIAL_COVERAGE, q)
        .unwrap_err()
        .contains("grid identity/model"));
    let mut q = spatial_coverage_args(&bad, true);
    q["frames"][1]
        .as_object_mut()
        .unwrap()
        .remove("opaque_background");
    assert!(call(DEEP_SPATIAL_COVERAGE, q)
        .unwrap_err()
        .contains("all or no reviewed opaque backgrounds"));
    let mut q = spatial_coverage_args(&bad, true);
    q["frames"][1]["sources"][0]["source_path"] =
        q["frames"][0]["sources"][0]["source_path"].clone();
    assert!(call(DEEP_SPATIAL_COVERAGE, q)
        .unwrap_err()
        .contains("duplicate original source path reused across frames"));
    let mut q = spatial_coverage_args(&bad, true);
    let p = fixture("spatial_coverage/Core-highmask.exr");
    let bytes = fs::read(&p).unwrap();
    q["frames"][0]["sources"][0]["source_path"] = json!(p);
    q["frames"][0]["sources"][0]["bytes"] = json!(bytes.len());
    q["frames"][0]["sources"][0]["sha256"] = json!(kimo_core::deps::sha256_hex(&bytes));
    assert!(call(DEEP_SPATIAL_COVERAGE, q)
        .unwrap_err()
        .contains("nonzero low 16 bits"));
    assert!(!bad.exists());
    assert_eq!(fs::read(out.join("manifest.json")).unwrap(), prior);
}
