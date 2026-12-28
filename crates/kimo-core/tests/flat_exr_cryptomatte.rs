//! Real ranked external Cryptomatte EXR through registered source and native selection.
use exr::prelude::*;
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    render,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "kimo-flat-aux-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn file(&self, n: &str) -> PathBuf {
        self.0.join(n)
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
fn pixel(f: &Frame, x: usize, y: usize) -> [f32; 4] {
    let i = (y * f.w + x) * 4;
    f.d[i..i + 4].try_into().unwrap()
}
fn near(g: [f32; 4], w: [f32; 4]) {
    for (a, b) in g.into_iter().zip(w) {
        assert!((a - b).abs() < 3e-5, "{g:?} != {w:?}")
    }
}
fn frame(s: &mut Session) -> std::result::Result<Frame, String> {
    render::prepare_at(&s.project, &mut s.cache, Some(0.5))?;
    render::render_frame_opts(&s.project, 0.5, &s.cache, true)
}
fn beauty(path: &Path, associated: bool, origin: Vec2<i32>) {
    let layer = Layer::new(
        (64, 36),
        LayerAttributes::named("beauty").with_position(origin),
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|p: Vec2<usize>| {
            let x = p.x();
            let (r, g, b, a) = if x < 16 {
                (4f32, 0f32, 0f32, 0.5f32)
            } else if x < 32 {
                (0., 0., 4., 0.5)
            } else if x < 48 {
                (0., 2., 0., 1.)
            } else {
                (0., 0., 0., 0.)
            };
            let k = if associated { a } else { 1. };
            (r * k, g * k, b * k, a)
        }),
    );
    Image::from_layer(layer)
        .write()
        .non_parallel()
        .to_file(path)
        .unwrap();
}
fn setup(b: &Path) -> (Session, Value) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":64,"height":36,"fps":24,"render_quality":"current"}),
    );
    call(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"input_gamut":0,"input_transfer":0,"working_gamut":0}}),
    );
    let asset = call(&mut s, "import_media", json!({"path":b}))["asset_id"].clone();
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let c = call(
        &mut s,
        "add_clip",
        json!({"track_id":t,"asset_id":asset,"source_type":"media","start":0,"duration":1}),
    )["clip_id"]
        .clone();
    (s, c)
}
// Independently checked MurmurHash3 x86-32 + exponent normalization (official
// Psyop reference formula; edge_298 raw 0x8050c467 -> 0x80d0c467).
// These IDs are *not* numeric float IDs; tiny negative floats differ by bits.
const HERO: u32 = 0x81ef6241;
const EDGE: u32 = 0x80d0c467;
const GLASS: u32 = 0xc17feb92;
const MANIFEST: &str = r#"{"ship,hero":"81ef6241","edge_298":"80d0c467","glass":"c17feb92"}"#;
fn crypto(path: &Path, origin: Vec2<i32>, manifest: &str, problem: &str, crop: bool) {
    let mut attrs = LayerAttributes::named("crypto").with_position(origin);
    for (field, value) in [
        ("name", "CryptoObject"),
        (
            "hash",
            if problem == "hash" {
                "WrongHash"
            } else {
                "MurmurHash3_32"
            },
        ),
        ("conversion", "uint32_to_float32"),
        ("manifest", manifest),
    ] {
        attrs.other.insert(
            Text::new_or_panic(format!("cryptomatte/3ae39a5/{field}")),
            AttributeValue::Text(Text::new_or_panic(value)),
        );
    }
    if problem == "sidecar" {
        attrs.other.insert(
            Text::new_or_panic("cryptomatte/3ae39a5/manif_file"),
            AttributeValue::Text(Text::new_or_panic("unapproved.json")),
        );
    }
    let last = if problem == "gap" {
        "CryptoObject02.A"
    } else {
        "CryptoObject01.A"
    };
    let channels = SpecificChannels::build()
        .with_channel("CryptoObject00.R")
        .with_channel("CryptoObject00.G")
        .with_channel("CryptoObject00.B")
        .with_channel("CryptoObject00.A")
        .with_channel("CryptoObject01.R")
        .with_channel("CryptoObject01.G")
        .with_channel("CryptoObject01.B")
        .with_channel(last);
    let layer = Layer::new(
        if crop { (48, 36) } else { (64, 36) },
        attrs,
        Encoding::SMALL_FAST_LOSSLESS,
        channels.with_pixel_fn(|p: Vec2<usize>| {
            let x = p.x();
            let (id0, w0, id1, w1, id2, w2) = if x < 16 {
                (HERO, 0.25f32, GLASS, 0.125f32, EDGE, 0.125f32)
            } else if x < 32 {
                (GLASS, 0.5, 0, 0., 0, 0.)
            } else if x < 48 {
                (HERO, 0.375, GLASS, 0.5, EDGE, 0.125)
            } else {
                (0, 0., 0, 0., 0, 0.)
            };
            let id0 = if problem == "transparent" && x == 52 {
                HERO
            } else if problem == "unknown" && x == 1 {
                0x12345678
            } else {
                id0
            };
            let w0 = if problem == "transparent" && x == 52 {
                1e-8
            } else if problem == "coverage" && x == 1 {
                0.75
            } else {
                w0
            };
            let w1 = if problem == "negative" && x == 1 {
                -0.125
            } else {
                w1
            };
            (
                f32::from_bits(id0),
                w0,
                f32::from_bits(id1),
                w1,
                f32::from_bits(id2),
                w2,
                0f32,
                0f32,
            )
        }),
    );
    let mut image = Image::from_layer(layer);
    image.attributes.display_window = IntegerBounds::new(origin, Vec2(64, 36));
    image.write().non_parallel().to_file(path).unwrap();
}
fn crypto_args(c: &Value, p: &Path, associated: bool) -> Value {
    json!({"clip_id":c,"path":p,"layer":"CryptoObject","part_index":0,
        "beauty_alpha":if associated{"associated"}else{"straight"}})
}
fn select(c: &Value, names: &str, mode: &str) -> Value {
    json!({"clip_id":c,"kind":"cryptomatte_select","strings":{"selection":names,"mode":mode}})
}
#[test]
fn exact_signed_hash_selection_sums_multiple_ranks_and_replaces_alpha() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    let a = d.file("ranked.exr");
    beauty(&b, true, Vec2(-5, 9));
    crypto(&a, Vec2(-5, 9), MANIFEST, "", true);
    let (mut s, c) = setup(&b);
    let r = call(
        &mut s,
        "attach_flat_exr_cryptomatte",
        crypto_args(&c, &a, true),
    );
    assert_eq!(
        r["manifest_names"],
        json!(["edge_298", "glass", "ship,hero"])
    );
    let f = call(
        &mut s,
        "add_effect",
        select(&c, r#"["ship,hero","edge_298"]"#, "cutout"),
    )["effect_id"]
        .clone();
    let actual = frame(&mut s).unwrap();
    // The render_frame_opts result is associated; input was HDR associated
    // red=2 at alpha=.5, hence straight red=4 and selected red=1.5 at .375.
    near(pixel(&actual, 8, 18), [1.5, 0., 0., 0.375]);
    near(pixel(&actual, 24, 18), [0.; 4]);
    near(pixel(&actual, 40, 18), [0., 1., 0., 0.5]);
    near(pixel(&actual, 52, 18), [0.; 4]);
    call(&mut s, "remove_effect", json!({"clip_id":c,"effect_id":f}));
    call(&mut s, "add_effect", select(&c, r#"["edge_298"]"#, "matte"));
    let actual = frame(&mut s).unwrap();
    near(pixel(&actual, 8, 18), [0.125, 0.125, 0.125, 1.]);
    near(pixel(&actual, 24, 18), [0., 0., 0., 1.]);
    near(pixel(&actual, 40, 18), [0.125, 0.125, 0.125, 1.]);
    near(pixel(&actual, 52, 18), [0., 0., 0., 1.]);
}
#[test]
fn malformed_metadata_rank_and_coverage_rejected_without_mutation() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    beauty(&b, false, Vec2(0, 0));
    let (mut s, c) = setup(&b);
    let before = serde_json::to_vec(&s.project).unwrap();
    for (i, m, problem, expected) in [
        (0, MANIFEST, "hash", "hash/conversion"),
        (
            1,
            r#"{"ship,hero":"81ef6241","edge_298":"8050c467"}"#,
            "",
            "name/hash mismatch",
        ),
        (
            2,
            r#"{"ship,hero":"81ef6241","ship,hero":"81ef6241"}"#,
            "",
            "duplicate name",
        ),
        (3, MANIFEST, "gap", "contiguous"),
        (4, MANIFEST, "unknown", "unknown ID bits"),
        (5, MANIFEST, "coverage", "coverage exceeds"),
        (6, MANIFEST, "negative", "invalid validity/alpha"),
        (7, MANIFEST, "sidecar", "unsupported custom metadata"),
        (8, MANIFEST, "transparent", "coverage exceeds"),
    ] {
        let a = d.file(&format!("bad-{i}.exr"));
        crypto(&a, Vec2(0, 0), m, problem, false);
        let err = dispatch(
            &mut s,
            "attach_flat_exr_cryptomatte",
            &crypto_args(&c, &a, false),
        )
        .unwrap_err();
        assert!(
            err.contains(expected),
            "{problem}: expected {expected}, got {err}"
        );
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    }
}
#[test]
fn exact_names_only_and_geometry_ordering_fail_closed() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    let a = d.file("ranked.exr");
    beauty(&b, false, Vec2(0, 0));
    crypto(&a, Vec2(0, 0), MANIFEST, "", false);
    let (mut s, c) = setup(&b);
    assert!(dispatch(
        &mut s,
        "add_effect",
        &select(&c, r#"["ship,hero"]"#, "matte")
    )
    .is_err());
    call(
        &mut s,
        "attach_flat_exr_cryptomatte",
        crypto_args(&c, &a, false),
    );
    for names in [
        r#"["ship*"]"#,
        r#"["SHIP,HERO"]"#,
        r#"["ship,hero","ship,hero"]"#,
        r#"[]"#,
    ] {
        assert!(
            dispatch(&mut s, "add_effect", &select(&c, names, "matte")).is_err(),
            "{names}"
        );
    }
    assert!(dispatch(
        &mut s,
        "add_effect",
        &json!({"clip_id":c,"kind":"depth_matte"})
    )
    .is_err());
    let fx = call(
        &mut s,
        "add_effect",
        json!({"clip_id":c,"kind":"blur","params":{"radius":2}}),
    )["effect_id"]
        .clone();
    let e = dispatch(
        &mut s,
        "add_effect",
        &select(&c, r#"["ship,hero"]"#, "matte"),
    )
    .unwrap_err();
    assert!(e.contains("precede geometry"), "{e}");
    call(&mut s, "remove_effect", json!({"clip_id":c,"effect_id":fx}));
    call(
        &mut s,
        "add_effect",
        select(&c, r#"["ship,hero"]"#, "matte"),
    );
    call(
        &mut s,
        "set_property",
        json!({"clip_id":c,"property":"x","value":5}),
    );
    let f = frame(&mut s).unwrap();
    near(pixel(&f, 13, 18), [0.25, 0.25, 0.25, 1.]);
    near(pixel(&f, 29, 18), [0., 0., 0., 1.]);
    crypto(&a, Vec2(0, 0), MANIFEST, "", true);
    let e = frame(&mut s).err().expect("changed paired file");
    assert!(e.contains("original bytes changed"), "{e}");
}
#[test]
fn source_identity_dependency_schema11_roundtrip() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    let a = d.file("ranked.exr");
    beauty(&b, false, Vec2(0, 0));
    crypto(&a, Vec2(0, 0), MANIFEST, "", false);
    let (mut s, c) = setup(&b);
    call(
        &mut s,
        "attach_flat_exr_cryptomatte",
        crypto_args(&c, &a, false),
    );
    call(&mut s, "add_effect", select(&c, r#"["glass"]"#, "cutout"));
    let expected = frame(&mut s).unwrap();
    assert!(s
        .project
        .external_refs()
        .iter()
        .any(|r| r.field.ends_with(".strings.aux_path") && Path::new(&r.path) == a));
    let p = d.file("crypto.kimo");
    call(&mut s, "save_project", json!({"path":p}));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 11);
    let mut t = Session::new();
    call(&mut t, "load_project", json!({"path":p}));
    assert_eq!(frame(&mut t).unwrap().d, expected.d);
    v["kimo"]["schema_version"] = json!(10);
    std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(dispatch(&mut t, "load_project", &json!({"path":p}))
        .unwrap_err()
        .contains("schema_version 11"));
}
#[test]
fn same_single_part_beauty_and_cryptomatte_file_is_a_real_plate() {
    let d = Temp::new();
    let b = d.file("combined.exr");
    let mut attrs = LayerAttributes::named("combined");
    for (field, value) in [
        ("name", "CryptoObject"),
        ("hash", "MurmurHash3_32"),
        ("conversion", "uint32_to_float32"),
        ("manifest", MANIFEST),
    ] {
        attrs.other.insert(
            Text::new_or_panic(format!("cryptomatte/3ae39a5/{field}")),
            AttributeValue::Text(Text::new_or_panic(value)),
        );
    }
    let channels = SpecificChannels::build()
        .with_channel("R")
        .with_channel("G")
        .with_channel("B")
        .with_channel("A")
        .with_channel("CryptoObject00.R")
        .with_channel("CryptoObject00.G")
        .with_channel("CryptoObject00.B")
        .with_channel("CryptoObject00.A");
    let layer = Layer::new(
        (64, 36),
        attrs,
        Encoding::SMALL_FAST_LOSSLESS,
        channels.with_pixel_fn(|_: Vec2<usize>| {
            // Associated HDR red at total alpha .5 and two equally weighted
            // IDs. Beauty and raw utility rank live in one genuine EXR part.
            (
                2f32,
                -0.5f32,
                1f32,
                0.5f32,
                f32::from_bits(HERO),
                0.25f32,
                f32::from_bits(EDGE),
                0.25f32,
            )
        }),
    );
    Image::from_layer(layer)
        .write()
        .non_parallel()
        .to_file(&b)
        .unwrap();
    let (mut s, c) = setup(&b);
    call(
        &mut s,
        "attach_flat_exr_cryptomatte",
        crypto_args(&c, &b, true),
    );
    call(
        &mut s,
        "add_effect",
        select(&c, r#"["edge_298"]"#, "cutout"),
    );
    let f = frame(&mut s).unwrap();
    near(pixel(&f, 30, 18), [1., -0.25, 0.5, 0.25]);
}
#[test]
fn historical_crypto_revision_keeps_reader_gate_and_validates_offline_structure() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    let a = d.file("ranked.exr");
    beauty(&b, false, Vec2(0, 0));
    crypto(&a, Vec2(0, 0), MANIFEST, "", false);
    let (mut s, c) = setup(&b);
    call(
        &mut s,
        "attach_flat_exr_cryptomatte",
        crypto_args(&c, &a, false),
    );
    call(
        &mut s,
        "add_effect",
        select(&c, r#"["ship,hero"]"#, "cutout"),
    );
    let before = frame(&mut s).unwrap();
    near(pixel(&before, 8, 18), [1., 0., 0., 0.25]);
    let group = call(&mut s, "group_clips", json!({"clip_ids":[c]}))["clip_id"].clone();
    let seq = call(
        &mut s,
        "publish_sequence_source",
        json!({"clip_id":group,"name":"Crypto revision"}),
    )["sequence_id"]
        .clone();
    let definition = &s.project.editorial.sequences[seq.as_str().unwrap()];
    let track = definition.tracks[0].id.clone();
    let local_clip = definition.tracks[0].clips[0].id.clone();
    // A supported canonical edit must inherit the real color pipeline,
    // rather than defaulting to a legacy local staging Project.
    call(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":seq,"expected_revision":1,"edits":[
            {"tool":"set_property","args":{"clip_id":local_clip,"property":"x","value":5}}
        ]}),
    );
    let expected = frame(&mut s).unwrap();
    near(pixel(&expected, 13, 18), pixel(&before, 8, 18));
    near(pixel(&expected, 29, 18), pixel(&before, 24, 18));
    call(
        &mut s,
        "save_sequence_revision",
        json!({"sequence_id":seq,"label":"Named matte","expected_revision":2}),
    );
    call(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":seq,"expected_revision":2,"edits":[
            {"tool":"delete_clip","args":{"clip_id":local_clip}},
            {"tool":"add_clip","args":{"track_id":track,"source_type":"solid","start":0,"duration":1,"color":[0,1,0]}}
        ]}),
    );
    let p = d.file("historic-crypto.kimo");
    call(&mut s, "save_project", json!({"path":p}));
    let v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    assert_eq!(
        v["kimo"]["schema_version"], 11,
        "history-only Cryptomatte may not collapse to revision schema10"
    );
    let mut old = v.clone();
    old["kimo"]["schema_version"] = json!(10);
    std::fs::write(&p, serde_json::to_vec(&old).unwrap()).unwrap();
    let mut loaded = Session::new();
    assert!(dispatch(&mut loaded, "load_project", &json!({"path":p}))
        .unwrap_err()
        .contains("schema_version 11"));
    // A corrupted stored consumer is refused at load without trying to
    // decode or silently accept its historical unsupported strings.
    let mut malformed = v.clone();
    let effects = malformed["editorial"]["sequence_versions"][seq.as_str().unwrap()]["Named matte"]
        ["sources"][seq.as_str().unwrap()]["tracks"][0]["clips"][0]["effects"]
        .as_array_mut()
        .unwrap();
    let e = effects
        .iter_mut()
        .find(|e| e["kind"] == "cryptomatte_select")
        .unwrap();
    e["strings"]["mode"] = json!("invented");
    std::fs::write(&p, serde_json::to_vec(&malformed).unwrap()).unwrap();
    // The historical companion does not have to be online to validate its
    // structure. A valid restoration later checks its exact original digest.
    let offline = d.file("temporarily-offline.exr");
    std::fs::rename(&a, &offline).unwrap();
    let err = dispatch(&mut loaded, "load_project", &json!({"path":p})).unwrap_err();
    assert!(err.contains("Cryptomatte mode"), "{err}");
    std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
    call(&mut loaded, "load_project", json!({"path":p}));
    std::fs::rename(&offline, &a).unwrap();
    call(
        &mut loaded,
        "restore_sequence_revision",
        json!({"sequence_id":seq,"label":"Named matte","expected_revision":3}),
    );
    let restored = frame(&mut loaded).unwrap();
    near(pixel(&restored, 13, 18), pixel(&expected, 13, 18));
    near(pixel(&restored, 29, 18), pixel(&expected, 29, 18));
}

// These authored SDK shot files are independent of the Rust EXR writer and
// have genuinely lossless mixed ZIP scanlines / PIZ clipped tiles, stable
// paired manifest names including exponent-normalized tiny negative IDs.
const SHOT_FPS: f64 = 24000. / 1001.;
const SHOT_FIRST: i64 = 1001;
const SHOT_RECORD: usize = 7;
const SHOT_W: usize = 32;
const SHOT_H: usize = 24;
fn shot_copy(d: &Temp) -> PathBuf {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/crypto_shot");
    let out = d.file("shot");
    std::fs::create_dir(&out).unwrap();
    for e in std::fs::read_dir(source).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), out.join(e.file_name())).unwrap();
    }
    out
}
fn shot_setup() -> (Session, Value) {
    let mut s = Session::new();
    call(
        &mut s,
        "new_project",
        json!({"width":SHOT_W,"height":SHOT_H,"fps":SHOT_FPS,"render_quality":"current"}),
    );
    call(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"working_gamut":0,"input_gamut":0,"input_transfer":0,"tone_map":false,"gamut_compress":false}}),
    );
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    (s, t)
}
fn shot_args(path: &Path, track: &Value, mode: &str) -> Value {
    let h = |n: &str| kimo_core::deps::sha256_hex(&std::fs::read(path.join(n)).unwrap());
    json!({"directory":path,"manifest_sha256":h("manifest.json"),"cryptomatte_manifest_sha256":h("cryptomatte.json"),"track_id":track,
        "record_start_frame":SHOT_RECORD,"selection":["ship,hero","edge_298"],"mode":mode})
}
fn shot_oracle(i: usize, x: usize, y: usize) -> ([f32; 4], f32) {
    let a = [0., 0.25, 0.5, 1.][(x + y + i) % 4];
    let hero = (x + 2 * i) % 9 < 4 && i != 3;
    let edge = (y + i) % 7 < 3 && i != 3;
    let m = a * ((if hero { 0.375 } else { 0. }) + (if edge { 0.125 } else { 0. }));
    (
        [
            1. + (x % 4) as f32 * 0.25 + i as f32 * 0.125,
            -0.5 + (y % 5) as f32 * 0.25,
            ((x + y) % 9) as f32 * 0.125,
            a,
        ],
        m,
    )
}
fn shot_frames(s: &mut Session, result: &Value, mode: &str) {
    for (i, row) in result["frames"].as_array().unwrap().iter().enumerate() {
        assert_eq!(row["source_frame"], SHOT_FIRST + i as i64);
        assert_eq!(row["record_frame"], SHOT_RECORD + i);
        let c = s
            .project
            .find_clip(row["clip_id"].as_str().unwrap())
            .unwrap();
        assert_eq!(c.effects.len(), 2);
        assert_eq!(c.effects[0].kind, "flat_exr_aux");
        assert_eq!(c.effects[1].kind, "cryptomatte_select");
        let spec: Value = serde_json::from_str(&c.effects[0].strings["profile"]).unwrap();
        assert_eq!(spec["crypto_shot"]["source_frame"], row["source_frame"]);
        assert_eq!(
            spec["crypto_shot"]["inline_manifest_sha256"],
            row["inline_manifest_sha256"]
        );
        assert_eq!(
            spec["crypto_shot"]["crypto_manifest_sha256"],
            result["verified_cryptomatte_manifest_sha256"]
        );
        assert_eq!(spec["beauty_sha256"], row["beauty_sha256"]);
        assert_eq!(spec["aux_sha256"], row["crypto_sha256"]);
        let asset = row["asset_id"].as_str().unwrap();
        assert_eq!(
            s.project.editorial.pinned_media[asset].sha256,
            row["beauty_sha256"].as_str().unwrap()
        );
        let t = (SHOT_RECORD + i) as f64 / SHOT_FPS;
        assert_eq!(c.start, t);
        render::prepare_at(&s.project, &mut s.cache, Some(t)).unwrap();
        let f = render::render_frame_opts(&s.project, t, &s.cache, true).unwrap();
        let mut raw = Vec::new();
        let mut beauty_raw = Vec::new();
        for y in 0..SHOT_H {
            for x in 0..SHOT_W {
                let (beauty, m) = shot_oracle(i, x, y);
                raw.extend(m.to_le_bytes());
                beauty_raw.extend(beauty.into_iter().flat_map(f32::to_le_bytes));
                let expected = if mode == "matte" {
                    [m, m, m, 1.]
                } else if m == 0. {
                    [0.; 4]
                } else {
                    [beauty[0] * m, beauty[1] * m, beauty[2] * m, m]
                };
                assert_eq!(
                    pixel(&f, x, y).map(f32::to_bits),
                    expected.map(f32::to_bits),
                    "frame {i} ({x},{y})"
                );
            }
        }
        assert_eq!(
            row["selected_coverage_f32le_sha256"],
            kimo_core::deps::sha256_hex(&raw)
        );
        assert_eq!(
            row["decoded_straight_rgba_f32le_sha256"],
            kimo_core::deps::sha256_hex(&beauty_raw)
        );
    }
}
#[test]
fn sdk_verified_cryptomatte_shot_editable_exact_mattes_schema_and_warm_pair_refusals() {
    let d = Temp::new();
    let root = shot_copy(&d);
    let (mut s, track) = shot_setup();
    let q = shot_args(&root, &track, "matte");
    let initial = serde_json::to_vec(&s.project).unwrap();
    let hist = call(&mut s, "history_list", json!({}));
    let mut dry = q.clone();
    dry["dry_run"] = json!(true);
    let planned = call(&mut s, "ingest_verified_cryptomatte_sequence", dry);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), initial);
    assert_eq!(call(&mut s, "history_list", json!({})), hist);
    let r = call(&mut s, "ingest_verified_cryptomatte_sequence", q);
    assert_eq!(planned["frames"], r["frames"]);
    let after = serde_json::to_vec(&s.project).unwrap();
    call(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), initial);
    call(&mut s, "redo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), after);
    shot_frames(&mut s, &r, "matte");
    // Actual native editable precomp command must not put this strict shot
    // into an unsupported canonical/nested ownership profile.
    let ids: Vec<_> = r["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["clip_id"].clone())
        .collect();
    assert!(dispatch(&mut s, "group_clips", &json!({"clip_ids":ids}))
        .unwrap_err()
        .contains("top-level"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), after);
    assert!(dispatch(&mut s, "project_set", &json!({"fps":24.})).is_err());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), after);
    let path = d.file("shot.kimo");
    call(&mut s, "save_project", json!({"path":path}));
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["kimo"]["schema_version"], 25);
    saved["kimo"]["schema_version"] = json!(24);
    let weak = d.file("weak.kimo");
    std::fs::write(&weak, serde_json::to_vec(&saved).unwrap()).unwrap();
    let before = serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(&mut s, "load_project", &json!({"path":weak})).is_err());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    call(&mut s, "load_project", json!({"path":path}));
    shot_frames(&mut s, &r, "matte");
    let at = (SHOT_RECORD + 3) as f64 / SHOT_FPS;
    for label in ["crypto", "frame"] {
        let path = root.join(format!("{label}_{:08}.exr", SHOT_FIRST + 3));
        let bytes = std::fs::read(&path).unwrap();
        let stamp = std::fs::metadata(&path).unwrap().modified().unwrap();
        render::prepare_at(&s.project, &mut s.cache, Some(at)).unwrap();
        render::render_frame_opts(&s.project, at, &s.cache, true).unwrap();
        let mut changed = bytes.clone();
        let n = changed.len();
        changed[n - 1] ^= 1;
        std::fs::write(&path, &changed).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
        assert!(
            render::prepare_at(&s.project, &mut s.cache, Some(at)).is_err(),
            "same-stat warm {label} accepted"
        );
        std::fs::write(&path, &bytes).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
        render::prepare_at(&s.project, &mut s.cache, Some(at)).unwrap();
        render::render_frame_opts(&s.project, at, &s.cache, true).unwrap();
    }
}
#[test]
fn sdk_verified_cryptomatte_shot_failed_late_pair_no_partial_project_and_cutout() {
    let d = Temp::new();
    let root = shot_copy(&d);
    let (mut s, track) = shot_setup();
    let before = serde_json::to_vec(&s.project).unwrap();
    let hist = call(&mut s, "history_list", json!({}));
    let cp = root.join("cryptomatte.json");
    let original_manifest = std::fs::read(&cp).unwrap();
    let mut manifest: Value = serde_json::from_slice(&original_manifest).unwrap();
    manifest["frames"][3]["beauty_sha256"] = manifest["frames"][0]["beauty_sha256"].clone();
    std::fs::write(&cp, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert!(dispatch(
        &mut s,
        "ingest_verified_cryptomatte_sequence",
        &shot_args(&root, &track, "cutout")
    )
    .unwrap_err()
    .contains("pair"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!(call(&mut s, "history_list", json!({})), hist);
    let last = root.join(format!("crypto_{:08}.exr", SHOT_FIRST + 3));
    let bytes = std::fs::read(&last).unwrap();
    let shortened = &bytes[..bytes.len() - 17];
    std::fs::write(&last, shortened).unwrap();
    let mut manifest: Value = serde_json::from_slice(&original_manifest).unwrap();
    manifest["frames"][3]["bytes"] = json!(shortened.len());
    manifest["frames"][3]["sha256"] = json!(kimo_core::deps::sha256_hex(shortened));
    std::fs::write(&cp, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert!(dispatch(
        &mut s,
        "ingest_verified_cryptomatte_sequence",
        &shot_args(&root, &track, "cutout")
    )
    .is_err());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!(call(&mut s, "history_list", json!({})), hist);
    std::fs::write(&last, &bytes).unwrap();
    std::fs::write(&cp, &original_manifest).unwrap();
    #[cfg(unix)]
    {
        let alias = d.file("linked.exr");
        std::fs::rename(&last, &alias).unwrap();
        std::os::unix::fs::symlink(&alias, &last).unwrap();
        assert!(dispatch(
            &mut s,
            "ingest_verified_cryptomatte_sequence",
            &shot_args(&root, &track, "cutout")
        )
        .is_err());
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
        std::fs::remove_file(&last).unwrap();
        std::fs::rename(&alias, &last).unwrap();
    }
    let r = call(
        &mut s,
        "ingest_verified_cryptomatte_sequence",
        shot_args(&root, &track, "cutout"),
    );
    shot_frames(&mut s, &r, "cutout");
    assert_eq!(std::fs::read(&last).unwrap(), bytes);
    assert_eq!(std::fs::read(&cp).unwrap(), original_manifest);
}
