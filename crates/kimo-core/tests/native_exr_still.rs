//! Actual ASWF SDK PIZ tiles + native EXR producer output through timeline.
use exr::prelude::*;
use kimo_core::{
    commands::{dispatch, Session},
    render,
};
use serde_json::json;
use std::path::{Path, PathBuf};

const W: usize = 300;
const H: usize = 270;
const FIXTURE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/exr/sdk-straight-piz-4tiles.exr"
));

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo native EXR {}-{stamp}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("native EXR fixture directory: {e}"),
            }
        }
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

fn sample(x: usize, y: usize) -> [f32; 4] {
    [
        ((x % 31) as f32 - 15.) / 8. + (x / 256) as f32 * 2. + (y / 256) as f32 * 4.,
        2. + (y % 53) as f32 / 16. + (x / 256) as f32 * 4. + (y / 256) as f32 * 8.,
        ((x % 17) as f32 - (y % 19) as f32) / 32.,
        ((x + y) % 5) as f32 / 4.,
    ]
}
fn project(w: usize, h: usize, managed: bool) -> Session {
    let mut s = Session::new();
    dispatch(
        &mut s,
        "project_set",
        &json!({"width":w,"height":h,"fps":25}),
    )
    .unwrap();
    if managed {
        dispatch(&mut s,"set_color_pipeline",&json!({"settings":{"enabled":true,"working_gamut":0,"input_gamut":0,"input_transfer":0}})).unwrap();
    }
    s
}
fn add(s: &mut Session, path: &Path) -> String {
    let asset = dispatch(s, "import_media", &json!({"path":path})).unwrap()["asset_id"].clone();
    let track = dispatch(s, "add_track", &json!({})).unwrap()["track_id"].clone();
    dispatch(
        s,
        "add_clip",
        &json!({"track_id":track,"source_type":"media","asset_id":asset,"start":0,"duration":1}),
    )
    .unwrap()["clip_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn sdk_mixed_half_float_piz_tiles_preserve_every_native_pixel() {
    let dir = Scratch::new();
    let path = dir.file("plate.EXR");
    std::fs::write(&path, FIXTURE).unwrap();
    assert_eq!(
        render::probe(path.to_str().unwrap()).unwrap(),
        (W as u32, H as u32, 0., 25.)
    );
    for managed in [true, false] {
        let mut s = project(W, H, managed);
        let clip = add(&mut s, &path);
        render::prepare_at(&s.project, &mut s.cache, Some(0.)).unwrap();
        let frames = s.cache.frames_of(&clip).unwrap();
        assert!(frames.still);
        assert_eq!(frames.working_linear, managed);
        if managed {
            let pixels = frames.get_float(0).unwrap();
            assert_eq!(pixels.len(), W * H * 4);
            for y in 0..H {
                for x in 0..W {
                    assert_eq!(
                        &pixels[(y * W + x) * 4..(y * W + x + 1) * 4],
                        &sample(x, y),
                        "pixel {x},{y}"
                    );
                }
            }
        } else {
            let pixels = frames.get(0).unwrap();
            assert_eq!(pixels.len(), W * H * 4);
            for y in 0..H {
                for x in 0..W {
                    let expected = sample(x, y).map(|v| (v.clamp(0., 1.) * 255. + 0.5) as u8);
                    assert_eq!(
                        &pixels[(y * W + x) * 4..(y * W + x + 1) * 4],
                        &expected,
                        "legacy pixel {x},{y}"
                    );
                }
            }
        }
    }
}

#[test]
fn native_piz_rgb_and_associated_beauty_composite_exactly_without_normalization() {
    let dir = Scratch::new();
    let plate = dir.file("plate.exr");
    let beauty = dir.file("beauty.exr");
    // This same Kimo PIZ writer/codec profile caused partial black tiles
    // via FFmpeg on a real studio plate. Native RGB also synthesizes A=1.
    let back = [0.25f32, 0.5, 0.75];
    let layer = Layer::new(
        (W, H),
        LayerAttributes::named("studio-plate"),
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgb(|_| (back[0], back[1], back[2])),
    );
    Image::from_layer(layer)
        .write()
        .non_parallel()
        .to_file(&plate)
        .unwrap();
    let mut attr = LayerAttributes::named("scene-linear-beauty");
    attr.comments=Some(Text::from("Native opaque scene-linear GGX direct-light beauty; associated (premultiplied) RGBA; no view or tone transform; alpha is pixel-sample geometric coverage."));
    let layer = Layer::new(
        (W, H),
        attr,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|p: Vec2<usize>| {
            let [r, g, b, a] = sample(p.x(), p.y());
            (r * a, g * a, b * a, a)
        }),
    );
    Image::from_layer(layer)
        .write()
        .non_parallel()
        .to_file(&beauty)
        .unwrap();
    let mut s = project(W, H, true);
    let bg = add(&mut s, &plate);
    let fg = add(&mut s, &beauty);
    render::prepare_at(&s.project, &mut s.cache, Some(0.)).unwrap();
    let raw = s.cache.frames_of(&fg).unwrap().get_float(0).unwrap();
    let background = s.cache.frames_of(&bg).unwrap().get_float(0).unwrap();
    let frame = render::render_frame_opts(&s.project, 0., &s.cache, true).unwrap();
    for y in 0..H {
        for x in 0..W {
            let [r, g, b, a] = sample(x, y);
            let i = (y * W + x) * 4;
            assert_eq!(&background[i..i + 4], &[back[0], back[1], back[2], 1.]);
            assert_eq!(
                &raw[i..i + 4],
                &if a == 0. { [0.; 4] } else { [r, g, b, a] }
            );
            for (j, q) in [r, g, b].into_iter().enumerate() {
                let expected = q * a + back[j] * (1. - a);
                assert!(
                    (frame.d[i + j] - expected).abs() < 2e-6,
                    "composite {x},{y},{j}: {} vs {expected}",
                    frame.d[i + j]
                );
            }
            assert_eq!(frame.d[i + 3], 1.);
        }
    }
}

#[test]
fn truncated_tile_fails_closed_after_successful_cache_and_preserves_old_master() {
    let dir = Scratch::new();
    let src = dir.file("damaged.exr");
    let out = dir.file("master.exr");
    std::fs::write(&src, FIXTURE).unwrap();
    let mut s = project(W, H, true);
    let clip = add(&mut s, &src);
    render::prepare_at(&s.project, &mut s.cache, Some(0.)).unwrap();
    assert!(s.cache.frames_of(&clip).is_some());
    // Preserve the valid header and offset table; damage only a later tile.
    std::fs::write(&src, &FIXTURE[..FIXTURE.len() - 127]).unwrap();
    std::fs::write(&out, b"existing master").unwrap();
    assert!(render::probe(src.to_str().unwrap()).is_ok());
    let err = dispatch(&mut s, "render_float_exr", &json!({"time":0,"path":out})).unwrap_err();
    assert!(
        !err.contains("unsupported ordinary EXR profile"),
        "corruption incorrectly categorized: {err}"
    );
    assert_eq!(std::fs::read(&out).unwrap(), b"existing master");
    assert!(s.cache.frames_of(&clip).is_none());
}

#[test]
fn explicit_alpha_metadata_rejects_emission_and_unsupported_window() {
    let dir = Scratch::new();
    let path = dir.file("emission.exr");
    let mut attr = LayerAttributes::named("sdk-associated");
    attr.other.insert(
        Text::from("kimoAlphaMode"),
        AttributeValue::Text(Text::from("associated")),
    );
    let layer = Layer::new(
        (16, 16),
        attr,
        Encoding::FAST_LOSSLESS,
        SpecificChannels::rgba(|_| (2f32, 0f32, 0f32, 0f32)),
    );
    Image::from_layer(layer)
        .write()
        .non_parallel()
        .to_file(&path)
        .unwrap();
    let mut s = project(16, 16, true);
    add(&mut s, &path);
    let error = render::prepare_at(&s.project, &mut s.cache, Some(0.)).unwrap_err();
    assert!(error.contains("nonzero RGB at zero alpha"), "{error}");
    let path = dir.file("offset.exr");
    let layer = Layer::new(
        (16, 16),
        LayerAttributes::named("offset").with_position(Vec2(-2, 3)),
        Encoding::FAST_LOSSLESS,
        SpecificChannels::rgba(|_| (0f32, 0f32, 0f32, 1f32)),
    );
    Image::from_layer(layer)
        .write()
        .non_parallel()
        .to_file(&path)
        .unwrap();
    assert!(render::probe(path.to_str().unwrap()).is_ok()); // registration remains possible
    let mut s = project(16, 16, true);
    add(&mut s, &path);
    let error = render::prepare_at(&s.project, &mut s.cache, Some(0.)).unwrap_err();
    assert!(
        error.contains("unsupported ordinary EXR profile") && error.contains("origin-zero"),
        "{error}"
    );
}

#[test]
fn native_sdk_exr_can_be_pinned_and_warm_cache_cannot_hide_changed_original() {
    let dir = Scratch::new();
    let path = dir.file("pinned.exr");
    let out = dir.file("master.exr");
    std::fs::write(&path, FIXTURE).unwrap();
    let mut s = project(W, H, true);
    let clip = add(&mut s, &path);
    let kimo_core::model::Source::Media { asset } = &s.project.find_clip(&clip).unwrap().source
    else {
        panic!("media clip")
    };
    let asset = asset.clone();
    dispatch(&mut s, "pin_original_media", &json!({"asset_ids":[asset]})).unwrap();
    render::prepare_at(&s.project, &mut s.cache, Some(0.)).unwrap();
    assert_eq!(
        &s.cache.frames_of(&clip).unwrap().get_float(0).unwrap()[..4],
        &sample(0, 0)
    );
    let mut changed = FIXTURE.to_vec();
    let i = changed.len() - 1;
    changed[i] ^= 1;
    std::fs::write(&path, &changed).unwrap();
    std::fs::write(&out, b"previous master").unwrap();
    assert!(dispatch(&mut s, "render_float_exr", &json!({"time":0,"path":out})).is_err());
    assert_eq!(std::fs::read(&out).unwrap(), b"previous master");
}
