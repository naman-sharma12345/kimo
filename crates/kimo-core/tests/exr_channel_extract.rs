//! Real multipart OpenEXR fixture, using both tiled and scanline encodings.
//! Verify exported native float samples and the managed engine's actual
//! bounded native EXR ingest path; no screenshots or simulated tool responses.
use exr::prelude::*;
use kimo_core::{
    commands::{dispatch, Session},
    render,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        // Windows wall-clock timestamps are not unique for parallel tests.
        // Create the directory exclusively, and never reuse stale files.
        let stamp=std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        for _ in 0..64 {
            let p=std::env::temp_dir().join(format!("kimo-exr-pass-{}-{stamp}-{}",std::process::id(),SEQUENCE.fetch_add(1,Ordering::Relaxed)));
            match std::fs::create_dir(&p) {
                Ok(())=>return Self(p),
                Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>continue,
                Err(e)=>panic!("create EXR fixture directory: {e}"),
            }
        }
        panic!("cannot allocate unique EXR fixture directory")
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(path: &Path) {
    fixture_encoded(path, Encoding::FAST_LOSSLESS);
}
fn fixture_encoded(path: &Path, first_encoding: Encoding) {
    let display = IntegerBounds::new(Vec2(-3, 5), Vec2(17, 16));
    let channels = || {
        SpecificChannels::build()
            .with_channel("beauty.R")
            .with_channel("beauty.G")
            .with_channel("beauty.B")
            .with_channel("beauty.A")
            .with_channel("Z")
            .with_channel("object.ID")
    };
    let layer0 = Layer::new(
        (17, 16),
        LayerAttributes::named("wrong.part").with_position(Vec2(-3, 5)),
        first_encoding,
        channels().with_pixel_fn(|_| (100f32, f16::from_f32(100.), 100f32, 1f32, 999f32, 1u32)),
    );
    let layer1 = Layer::new(
        (17, 16),
        LayerAttributes::named("actual.pass").with_position(Vec2(-1, 4)),
        Encoding::SMALL_FAST_LOSSLESS,
        channels().with_pixel_fn(|pos: Vec2<usize>| {
            let a = 0.25f32;
            (
                (2. + pos.x() as f32 / 8.) * a,
                f16::from_f32(-0.5 * a),
                0.75 * a,
                a,
                20. + pos.y() as f32,
                if pos.x() == 4 { 16_777_217u32 } else { 123u32 },
            )
        }),
    );
    let mut image = Image::empty(ImageAttributes::new(display))
        .with_layer(layer0)
        .with_layer(layer1);
    image.attributes.chromaticities = Some(exr::meta::attribute::Chromaticities {
        red: Vec2(0.64, 0.33),
        green: Vec2(0.30, 0.60),
        blue: Vec2(0.15, 0.06),
        white: Vec2(0.3127, 0.329),
    });
    image.write().non_parallel().to_file(path).unwrap();
}

fn pixels(path: &Path) -> Vec<[f32; 4]> {
    read_first_rgba_layer_from_file(
        path,
        |size, _| vec![vec![[0f32; 4]; size.width()]; size.height()],
        |rows, pos, (r, g, b, a): (f32, f32, f32, f32)| rows[pos.y()][pos.x()] = [r, g, b, a],
    )
    .unwrap()
    .layer_data
    .channel_data
    .pixels
    .into_iter()
    .flatten()
    .collect()
}

fn color_args(src: &Path, dst: &Path) -> Value {
    json!({"source_path":src,"path":dst,"part_index":1,"channels":{"r":"beauty.R","g":"beauty.G","b":"beauty.B","a":"beauty.A"},"domain":"color","alpha_mode":"associated"})
}

#[test]
fn extracts_exact_named_planes_from_chosen_part_with_registered_window_and_alpha() {
    let dir = Scratch::new();
    let src = dir.file("multipart.exr");
    fixture(&src);
    let mut s = Session::new();
    let info = dispatch(&mut s, "inspect_float_media", &json!({"path":src})).unwrap();
    assert_eq!(info["layers"][1]["part_name"], "actual.pass");
    assert_eq!(info["layers"][1]["display_origin"], json!([-3, 5]));
    let out = dir.file("beauty.exr");
    let r = dispatch(&mut s, "extract_exr_channels", &color_args(&src, &out)).unwrap();
    assert_eq!(r["mapped_pixels"], 225); // 15x15 visible intersection
    assert_eq!(r["output_origin"], json!([0, 0]));
    assert_eq!(r["chromaticities_embedded"], true);
    let pic = pixels(&out);
    assert_eq!(pic.len(), 17 * 16);
    for y in 0..16 {
        for x in 0..17 {
            let want = if x >= 2 && y < 15 {
                [2. + (x - 2) as f32 / 8., -0.5, 0.75, 0.25]
            } else {
                [0.; 4]
            };
            assert_eq!(pic[y * 17 + x], want);
        }
    }
    let z = dir.file("depth.exr");
    let q = json!({"source_path":src,"path":z,"part_index":1,"channels":{"r":"Z","g":"Z","b":"Z"},"domain":"data"});
    let result = dispatch(&mut s, "extract_exr_channels", &q).unwrap();
    assert_eq!(result["chromaticities_embedded"], false);
    assert_eq!(result["domain"], "raw_data");
    let depth = pixels(&z);
    assert_eq!(depth[0], [0.; 4]);
    assert_eq!(depth[2], [21., 21., 21., 1.]);
    assert_eq!(depth[14 * 17 + 16], [35., 35., 35., 1.]);

    // Both output files are real zero-origin flat RGBA EXR, eligible for
    // the unchanged managed ingest path. Match input and working gamut
    // explicitly; named data channels are not display-transformed.
    dispatch(
        &mut s,
        "project_set",
        &json!({"width":17,"height":16,"fps":24}),
    )
    .unwrap();
    dispatch(
        &mut s,
        "set_color_pipeline",
        &json!({"settings":{"enabled":true,"working_gamut":0,"input_gamut":0,"input_transfer":0}}),
    )
    .unwrap();
    let asset = dispatch(&mut s, "import_media", &json!({"path":out})).unwrap()["asset_id"].clone();
    let track = dispatch(&mut s, "add_track", &json!({})).unwrap()["track_id"].clone();
    dispatch(
        &mut s,
        "add_clip",
        &json!({"track_id":track,"source_type":"media","asset_id":asset,"start":0,"duration":1}),
    )
    .unwrap();
    render::prepare_at(&s.project, &mut s.cache, Some(0.)).unwrap();
    let f = render::render_frame_opts(&s.project, 0., &s.cache, true).unwrap();
    let i = 2 * 4;
    for (got, want) in f.d[i..i + 4].iter().zip([0.5, -0.125, 0.1875, 0.25]) {
        assert!((*got - want).abs() < 3e-6, "{got} != {want}")
    }
    assert_eq!(&f.d[..4], &[0.; 4]);
}

#[test]
fn rejects_missing_lossy_and_ambiguous_routes_without_touching_master() {
    let dir = Scratch::new();
    let src = dir.file("source.exr");
    fixture(&src);
    let dst = dir.file("out.exr");
    std::fs::write(&dst, b"existing master").unwrap();
    let mut s = Session::new();
    let good = color_args(&src, &dst);
    for (key, value) in [
        ("part_index", json!(3)),
        ("alpha_mode", Value::Null),
        ("channels", json!({"r":"not_present","g":"Z","b":"Z"})),
        ("channels", json!({"r":"object.ID","g":"Z","b":"Z"})),
        ("domain", json!("data")),
    ] {
        let mut bad = good.clone();
        bad[key] = value;
        assert!(
            dispatch(&mut s, "extract_exr_channels", &bad).is_err(),
            "{bad}"
        );
        assert_eq!(std::fs::read(&dst).unwrap(), b"existing master");
    }
    let original = std::fs::read(&src).unwrap();
    let mut bad = good.clone();
    bad["path"] = json!(src);
    assert!(dispatch(&mut s, "extract_exr_channels", &bad).is_err());
    assert_eq!(std::fs::read(&src).unwrap(), original);
    // The same named ID has values outside the exact float32 integer
    // representation range at x=4; reject rather than round silently.
    let q = json!({"source_path":src,"path":dst,"part_index":1,"channels":{"r":"object.ID","g":"Z","b":"Z"},"domain":"data"});
    assert!(dispatch(&mut s, "extract_exr_channels", &q)
        .unwrap_err()
        .contains("exactly representable"));
    assert_eq!(std::fs::read(&dst).unwrap(), b"existing master");
}

#[test]
fn unselected_part_cannot_bypass_block_budget() {
    let dir = Scratch::new();
    let src = dir.file("oversized-tile.exr");
    fixture(&src);
    // Patch the multipart fixture's tiled (second) part, while extracting
    // the untouched first part. The nominal tile dimensions are consumed
    // by the codec even for a corrupt chunk offset referencing that part.
    let mut bytes = std::fs::read(&src).unwrap();
    let marker = b"tiles\0tiledesc\0";
    let i = bytes
        .windows(marker.len())
        .position(|s| s == marker)
        .expect("tile attribute");
    let payload = i + marker.len() + 4;
    bytes[payload..payload + 4].copy_from_slice(&65535u32.to_le_bytes());
    bytes[payload + 4..payload + 8].copy_from_slice(&65535u32.to_le_bytes());
    std::fs::write(&src, &bytes).unwrap();
    let dst = dir.file("old.exr");
    std::fs::write(&dst, b"old master").unwrap();
    let mut q = color_args(&src, &dst);
    q["part_index"] = json!(0);
    let msg = dispatch(&mut Session::new(), "extract_exr_channels", &q).unwrap_err();
    assert!(
        msg.contains("block size overflow") || msg.contains("128 MiB"),
        "{msg}"
    );
    assert_eq!(std::fs::read(&dst).unwrap(), b"old master");
}

#[test]
fn offset_to_wrong_part_fails_before_decompressing() {
    let dir = Scratch::new();
    let src = dir.file("wrong-part.exr");
    fixture_encoded(&src, Encoding::SMALL_FAST_LOSSLESS);
    // Both parts have the same chunk encoding, sizes and sample types. A
    // wrong part number is therefore not necessarily malformed pixel bytes.
    let meta = MetaData::read_from_file(&src, true).unwrap();
    let mut bytes = std::fs::read(&src).unwrap();
    let mut pos = 8; // magic and version field
    for _ in &meta.headers {
        while bytes[pos] != 0 {
            for _ in 0..2 {
                // NUL-terminated attribute name and type
                pos += bytes[pos..].iter().position(|&c| c == 0).unwrap() + 1;
            }
            let len = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
            pos += 4 + len;
        }
        pos += 1;
    }
    assert_eq!(bytes[pos], 0, "multipart header-list terminator");
    pos += 1;
    pos += 8 * meta.headers[0].chunk_count;
    let selected_chunk = u64::from_le_bytes(bytes[pos..pos + 8].try_into().unwrap()) as usize;
    assert_eq!(
        &bytes[selected_chunk..selected_chunk + 4],
        &1i32.to_le_bytes()
    );
    bytes[selected_chunk..selected_chunk + 4].copy_from_slice(&0i32.to_le_bytes());
    std::fs::write(&src, bytes).unwrap();
    let dst = dir.file("out.exr");
    let msg = dispatch(
        &mut Session::new(),
        "extract_exr_channels",
        &color_args(&src, &dst),
    )
    .unwrap_err();
    assert!(msg.contains("different part"), "{msg}");
    assert!(!dst.exists());
}
