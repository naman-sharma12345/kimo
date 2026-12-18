//! A small, synthetic layered VFX shot through the actual import, preview,
//! path-key editor, project persistence and MP4 export commands.
use kimo_core::commands::{dispatch, Session};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const W: usize = 128;
const H: usize = 96;
const FPS: usize = 8;
const N: usize = 4;
const T: f64 = 0.25;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "kimo-layered-vfx-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn call(s: &mut Session, name: &str, args: Value) -> Value {
    dispatch(s, name, &args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn ffmpeg(cmd: &mut Command) -> Vec<u8> {
    let out = cmd
        .output()
        .expect("FFmpeg must be installed for the VFX fixture");
    assert!(
        out.status.success(),
        "FFmpeg: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

// One straight-alpha ProRes 4444 pass, with a colored strip on transparent black.
// Write raw RGBA to a file to avoid platform-specific pipe behavior.
fn pass(dir: &Path, name: &str, x0: usize, rgb: [u8; 3], alpha: u8) -> PathBuf {
    let mut frame = vec![0; W * H * 4];
    for y in 16..80 {
        for x in x0..x0 + 24 {
            let p = (y * W + x) * 4;
            frame[p..p + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], alpha]);
        }
    }
    let raw = dir.join(format!("{name}.rgba"));
    let mov = dir.join(format!("{name}.mov"));
    fs::write(&raw, frame.repeat(N)).unwrap();
    ffmpeg(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "rawvideo",
                "-pixel_format",
                "rgba",
                "-video_size",
                "128x96",
                "-framerate",
                "8",
                "-i",
            ])
            .arg(&raw)
            .args([
                "-vf",
                "scale=out_color_matrix=bt709,format=yuva444p10le",
                "-c:v",
                "prores_ks",
                "-profile:v",
                "4444",
                "-threads",
                "1",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
                "-colorspace",
                "bt709",
            ])
            .arg(&mov),
    );
    mov
}

fn track(s: &mut Session) -> Value {
    call(s, "add_track", json!({}))["track_id"].clone()
}

fn solid(s: &mut Session) -> Value {
    let tr = track(s);
    call(
        s,
        "add_clip",
        json!({"track_id":tr,"source_type":"solid","color":[0.25,0.25,0.25],
        "start":0,"duration":N as f64 / FPS as f64}),
    )["clip_id"]
        .clone()
}

fn media(s: &mut Session, path: &Path) -> Value {
    let asset = call(s, "import_media", json!({"path":path}))["asset_id"].clone();
    let tr = track(s);
    call(
        s,
        "add_clip",
        json!({"track_id":tr,"source_type":"media","asset_id":asset,
        "start":0,"duration":N as f64 / FPS as f64}),
    )["clip_id"]
        .clone()
}

fn path_points(x0: usize, x1: usize) -> Value {
    json!([{"x":x0 as f64/W as f64,"y":8.0/H as f64},
           {"x":x1 as f64/W as f64,"y":8.0/H as f64},
           {"x":x1 as f64/W as f64,"y":88.0/H as f64},
           {"x":x0 as f64/W as f64,"y":88.0/H as f64}])
}

fn decode(path: &Path) -> Vec<u8> {
    ffmpeg(
        Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(path)
            .args([
                "-map", "0:v:0", "-f", "rawvideo", "-pix_fmt", "rgba", "-threads", "1", "-",
            ]),
    )
}

fn preview(s: &mut Session, dir: &Path, tag: &str, time: f64, hide: Option<&Value>) -> Vec<u8> {
    let png = dir.join(format!("{tag}.png"));
    let mut args = json!({"time":time,"path":png});
    if let Some(clip) = hide {
        args["hide"] = json!([clip]);
    }
    call(s, "render_frame", args);
    let bytes = decode(&png);
    assert_eq!(bytes.len(), W * H * 4);
    bytes
}

fn pixel(frame: &[u8], x: usize, y: usize) -> [u8; 3] {
    let i = (y * W + x) * 4;
    frame[i..i + 3].try_into().unwrap()
}
fn close(actual: [u8; 3], expected: [u8; 3], tolerance: u8, label: &str) {
    assert!(
        actual
            .iter()
            .zip(expected)
            .all(|(a, b)| a.abs_diff(b) <= tolerance),
        "{label}: {actual:?} != {expected:?} within {tolerance}"
    );
}

#[test]
fn layered_vfx_matte_survives_reopen_and_mp4_export() {
    let f = Fixture::new();
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":W,"height":H,"fps":FPS,"render_quality":"current"}),
    );
    solid(&mut s);
    let _beauty = media(&mut s, &pass(&f.0, "beauty", 16, [230, 45, 35], 255));
    let shadow = media(&mut s, &pass(&f.0, "shadow", 52, [0, 0, 0], 128));
    let _glow = media(&mut s, &pass(&f.0, "glow", 88, [30, 150, 235], 160));
    let foreground = solid(&mut s);
    let points = path_points(4, 12);
    let mask = call(
        &mut s,
        "add_mask",
        json!({"clip_id":foreground,"kind":"path","points":points}),
    )["mask_id"]
        .clone();
    for time in [0.0, T] {
        call(
            &mut s,
            "set_mask_path_key",
            json!({"clip_id":foreground,"mask_id":mask,"time":time,"points":points}),
        );
    }

    let before = preview(&mut s, &f.0, "before", T, None);
    let bg = pixel(&before, 8, 8);
    // Transparent regions remain background; each independent pass is visible.
    close(pixel(&before, 44, 48), bg, 2, "transparent gap");
    let red = pixel(&before, 28, 48);
    let dark = pixel(&before, 64, 48);
    let blue = pixel(&before, 100, 48);
    assert!(red[0] > 180 && red[0] > red[1] + 60, "beauty: {red:?}");
    assert!(dark[0] < bg[0] && dark[0] > 0, "soft shadow: {dark:?}");
    assert!(
        blue[2] > bg[2] + 50 && blue[2] > blue[0] + 50,
        "glow: {blue:?}"
    );
    let hidden = preview(&mut s, &f.0, "shadow-hidden", T, Some(&shadow));
    close(pixel(&hidden, 64, 48), bg, 2, "hide shadow only");
    close(
        pixel(&hidden, 28, 48),
        red,
        0,
        "beauty unchanged when hiding shadow",
    );
    close(
        pixel(&hidden, 100, 48),
        blue,
        0,
        "glow unchanged when hiding shadow",
    );

    // Correct an intentionally misplaced second mask key. The first key stays put.
    call(
        &mut s,
        "set_mask_path_key",
        json!({"clip_id":foreground,"mask_id":mask,"time":T,"points":path_points(16,40)}),
    );
    let corrected = preview(&mut s, &f.0, "corrected", T, None);
    close(
        pixel(&corrected, 28, 48),
        bg,
        2,
        "foreground occludes beauty",
    );
    close(pixel(&corrected, 64, 48), dark, 0, "shadow remains");
    close(pixel(&corrected, 100, 48), blue, 0, "glow remains");
    let first = preview(&mut s, &f.0, "first", 0.0, None);
    close(
        pixel(&first, 28, 48),
        red,
        0,
        "first mask key not overwritten",
    );

    let path = f.0.join("shot.kimo");
    call(&mut s, "save_project", json!({"path":path}));
    let mut reopened = Session::new();
    call(&mut reopened, "load_project", json!({"path":path}));
    let after = preview(&mut reopened, &f.0, "reopened", T, None);
    assert_eq!(corrected, after, "reopened preview must be pixel-identical");

    let mp4 = f.0.join("shot.mp4");
    call(
        &mut reopened,
        "export",
        json!({"path":mp4,"crf":12,"audio":false}),
    );
    let all = decode(&mp4);
    let stride = W * H * 4;
    assert_eq!(all.len(), N * stride, "export frame count");
    for i in [0, 2] {
        let actual = &all[i * stride..(i + 1) * stride];
        let expected = if i == 0 { &first } else { &after };
        // Sample safely inside the flat regions; H.264 uses 4:2:0 chroma.
        for (x, y) in [
            (8, 8),
            (28, 48),
            (44, 48),
            (64, 48),
            (80, 48),
            (100, 48),
            (120, 48),
        ] {
            close(
                pixel(actual, x, y),
                pixel(expected, x, y),
                6,
                "decoded export vs preview",
            );
        }
    }
}
