//! A process-wide legacy base may be changed by another project. Its relative
//! names must not select a scoped absolute pin belonging to another directory.
use kimo_core::{
    commands::{dispatch, Session},
    model::Source,
    render,
    sequence::pins::{Kind, Pin},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "kimo-pin-alias-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Base(Option<PathBuf>);
impl Drop for Base {
    fn drop(&mut self) {
        kimo_core::deps::set_base_dir(self.0.take());
    }
}
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn lut(path: &Path, r: f32, g: f32, b: f32) {
    let mut v = "LUT_3D_SIZE 2\n".to_string();
    for _ in 0..8 {
        v += &format!("{r} {g} {b}\n");
    }
    fs::write(path, v).unwrap();
}
fn image(p: &kimo_core::model::Project, t: f64) -> Vec<f32> {
    let mut cache = render::Cache::new();
    render::prepare_at(p, &mut cache, Some(t)).unwrap();
    render::render_frame(p, t, &cache).unwrap().d
}
#[test]
fn scoped_pins_never_resolve_relative_names_against_another_project_base() {
    let _restore = Base(kimo_core::deps::base_dir().map(|p| p.as_ref().clone()));
    let tmp = Temp::new();
    let other = tmp.0.join("other");
    let actual = tmp.0.join("actual");
    fs::create_dir(&other).unwrap();
    fs::create_dir(&actual).unwrap();
    let pinned_lut = other.join("look.cube");
    let relative_lut = actual.join("look.cube");
    lut(&pinned_lut, 0.8, 0.1, 0.2);
    lut(&relative_lut, 0.2, 0.1, 0.8);
    let pinned_font = other.join("same.ttf");
    let relative_font = actual.join("same.ttf");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fonts/Montserrat-Var.ttf"),
        &pinned_font,
    )
    .unwrap();
    let fallback = kimo_core::text::system_fallback_font()
        .expect("test runner needs an independent real system font");
    fs::copy(fallback, &relative_font).unwrap();
    assert_ne!(
        fs::read(&pinned_font).unwrap(),
        fs::read(&relative_font).unwrap()
    );
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":160,"height":90,"fps":24,"render_quality":"current"}),
    );
    s.project.base_dir = Some(actual.clone());
    kimo_core::deps::set_base_dir(Some(actual.clone()));
    let tr = op(&mut s, "add_track", json!({}))["track_id"].clone();
    let c = op(
        &mut s,
        "add_clip",
        json!({"track_id":tr,"source_type":"solid","color":[0.3,0.4,0.5],"start":0,"duration":1}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    op(
        &mut s,
        "add_effect",
        json!({"clip_id":c,"kind":"lut","params":{"intensity":1},"strings":{"path":"look.cube"}}),
    );
    let text=op(&mut s,"add_text",json!({"track_id":tr,"text":"Wg@ Q","font":"same.ttf","size":34,"start":1,"duration":1,"color":[1,1,1]}))["clip_id"].as_str().unwrap().to_owned();
    let inactive = op(
        &mut s,
        "add_clip",
        json!({"track_id":tr,"source_type":"solid","color":[0.3,0.4,0.5],"start":2,"duration":1}),
    )["clip_id"]
        .clone();
    op(
        &mut s,
        "add_effect",
        json!({"clip_id":inactive,"kind":"lut","params":{"intensity":1},"strings":{"path":pinned_lut}}),
    );
    op(
        &mut s,
        "add_text",
        json!({"track_id":tr,"text":"PIN","font":pinned_font,"size":20,"start":3,"duration":1,"color":[1,1,1]}),
    );
    for (path, kind) in [(&pinned_lut, Kind::Lut), (&pinned_font, Kind::Font)] {
        let fp = kimo_core::proxy::fingerprint(path).unwrap();
        s.project.editorial.pinned_sequence_inputs.insert(
            path.to_string_lossy().into_owned(),
            Pin {
                kind,
                sha256: fp.sha256,
                bytes: fp.stamp.bytes,
            },
        );
    }
    let mut oracle = s.project.clone();
    oracle.find_clip_mut(&c).unwrap().effects[0]
        .strings
        .insert("path".into(), relative_lut.to_string_lossy().into_owned());
    if let Source::Text { font, .. } = &mut oracle.find_clip_mut(&text).unwrap().source {
        *font = relative_font.to_string_lossy().into_owned()
    } else {
        panic!("expected text")
    }
    // This deterministic setup is the actual inter-project race state: a
    // different loaded session last changed the legacy process-global base.
    // The rendering project still explicitly owns directory `actual`.
    kimo_core::deps::set_base_dir(Some(other));
    let expected_lut = image(&oracle, 0.25);
    let expected_font = image(&oracle, 1.25);
    let got_lut = image(&s.project, 0.25);
    let got_font = image(&s.project, 1.25);
    assert!(
        expected_lut[2] > expected_lut[0] + 0.4,
        "real distinct blue LUT oracle"
    );
    assert!(
        expected_font.chunks_exact(4).any(|p| p[0] > 0.95),
        "real text oracle"
    );
    assert!(got_lut==expected_lut&&got_font==expected_font,"cross-base scoped alias incorrectly selected another project's pin; LUT actual {:?} versus expected {:?}, actual font bitmap equality {}",&got_lut[..4],&expected_lut[..4],got_font==expected_font);
}
