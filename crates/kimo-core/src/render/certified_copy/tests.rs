use super::*;
use crate::commands::{dispatch, Session};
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
                "kimo-certified-copy-{}-{}",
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
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn fixture(path: &Path, b: u32, sar: &str, tag: &str) {
    let params =
        format!("colorprim={tag}:transfer={tag}:colormatrix={tag}:open-gop=0:repeat-headers=1");
    let o = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=96x64:r=25:d=4",
            "-vf",
            &format!("setsar={sar}"),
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
            "50",
            "-bf",
            &b.to_string(),
            "-sc_threshold",
            "0",
            "-threads:v",
            "1",
            "-pix_fmt",
            "yuv420p",
            "-x264-params",
            &params,
            "-color_range",
            "tv",
            "-colorspace",
            tag,
            "-color_primaries",
            tag,
            "-color_trc",
            tag,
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
fn call(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn project(path: &Path, duration: f64) -> Project {
    let mut s = Session::new();
    call(
        &mut s,
        "new_project",
        json!({"width":96,"height":64,"fps":25,"render_quality":"legacy"}),
    );
    let a = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
    call(
        &mut s,
        "add_clip",
        json!({"track_id":tr,"source_type":"media","asset_id":a,"start":0,"duration":duration}),
    );
    s.project
}
#[test]
fn certified_copy_actual_full_b_frame_source_and_output_enforce_exact_native_hashes() {
    let t = Temp::new();
    let src = t.path("source.mp4");
    let out = t.path("delivery.mp4");
    fixture(&src, 2, "1", "bt709");
    let p = project(&src, 4.);
    let plan = CertifiedCopy::prepare(&p).unwrap();
    assert_eq!(plan.frames, 100);
    assert!(plan
        .inventory
        .packets
        .iter()
        .any(|p| p.presentation != p.decode));
    assert_eq!(plan.inventory.images.len(), 100);
    let check = plan.render_and_verify(&out).unwrap();
    assert_eq!(check["decoded_frames"], 100);
    assert_eq!(check["all_packet_payload_sha256_equal"], true);
    assert_eq!(check["complete_native_yuv420p_frame_sha256_equal"], true);
    let private = plan.snapshot.member().parent().unwrap().to_owned();
    drop(plan);
    assert!(!private.exists());
    let raw = |path: &Path| {
        Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(path)
            .args([
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-dn",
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
            .unwrap()
    };
    let a = raw(&src);
    let b = raw(&out);
    assert!(a.status.success() && b.status.success());
    assert_eq!(a.stdout.len(), 100 * 96 * 64 * 3 / 2);
    assert_eq!(a.stdout, b.stdout);
}
#[test]
fn average_fps_vfr_trimmed_b_tail_and_nonidentity_metadata_refuse_copy() {
    let t = Temp::new();
    let cfr = t.path("cfr-no-b.mp4");
    fixture(&cfr, 0, "1", "bt709");
    let vfr = t.path("same-average-vfr.mp4");
    let o=Command::new("ffmpeg").args(["-v","error","-nostdin","-copyts","-i"]).arg(&cfr).args(["-an","-c:v","copy","-bsf:v","setts=pts=PTS-20*eq(mod(N\\,2)\\,1)*lt(N\\,99):dts=DTS-20*eq(mod(N\\,2)\\,1)*lt(N\\,99):duration=DURATION","-video_track_timescale","1000"]).arg(&vfr).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let h = certified_seek::probe(
        &vfr,
        &["-show_streams", "-show_format"],
        HEADER_CAP,
        deadline().unwrap(),
    )
    .unwrap();
    assert_eq!(h["streams"][0]["avg_frame_rate"], "25/1");
    let rows = certified_seek::probe(
        &vfr,
        &["-show_packets", "-select_streams", "v:0"],
        1 << 20,
        deadline().unwrap(),
    )
    .unwrap();
    let mut pts: Vec<i64> = rows["packets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| int(&p["pts"]).unwrap())
        .collect();
    pts.sort_unstable();
    assert!(pts.windows(2).any(|w| w[1] - w[0] != 40));
    assert!(CertifiedCopy::prepare(&project(&vfr, 4.)).is_err());
    let b = t.path("closed-gop-b.mp4");
    fixture(&b, 2, "1", "bt709");
    assert!(CertifiedCopy::prepare(&project(&b, 99. / 25.)).is_err());
    let sar = t.path("anamorphic.mp4");
    fixture(&sar, 2, "4/3", "bt709");
    assert!(CertifiedCopy::prepare(&project(&sar, 4.)).is_err());
    let sd = t.path("other-color.mp4");
    fixture(&sd, 2, "1", "smpte170m");
    assert!(CertifiedCopy::prepare(&project(&sd, 4.)).is_err());
}
#[test]
fn verified_copy_never_consumes_same_stat_original_mutation_after_admission() {
    let t = Temp::new();
    let src = t.path("mutating.mp4");
    fixture(&src, 2, "1", "bt709");
    fs::OpenOptions::new()
        .append(true)
        .open(&src)
        .unwrap()
        .write_all(b"\0\0\0\x0cfree1234")
        .unwrap();
    let plan = CertifiedCopy::prepare(&project(&src, 4.)).unwrap();
    let mt = fs::metadata(&src).unwrap().modified().unwrap();
    let mut b = fs::read(&src).unwrap();
    let end = b.len() - 1;
    b[end] ^= 1;
    fs::write(&src, &b).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&src)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(mt))
        .unwrap();
    let out = t.path("should-not-exist.mp4");
    assert!(plan
        .render_and_verify(&out)
        .unwrap_err()
        .contains("original changed"));
    assert!(!out.exists());
    assert!(plan.verify_current().is_err());
    assert_ne!(fs::read(plan.snapshot.member()).unwrap(), b);
}
#[test]
fn certified_copy_packet_and_decoded_evidence_cannot_be_forged_or_truncated() {
    let t = Temp::new();
    let src = t.path("source.mp4");
    fixture(&src, 2, "1", "bt709");
    let end = deadline().unwrap();
    let rate = FrameRate::new(25, 1);
    let h = certified_seek::probe(
        &src,
        &[
            "-show_streams",
            "-show_format",
            "-show_chapters",
            "-show_data_hash",
            "sha256",
        ],
        HEADER_CAP,
        end,
    )
    .unwrap();
    let rows = certified_seek::probe(
        &src,
        &[
            "-show_packets",
            "-select_streams",
            "v:0",
            "-show_data_hash",
            "sha256",
            "-show_entries",
            "packet=pts,dts,duration,pos,size,flags,data_hash:packet_side_data",
        ],
        1 << 20,
        end,
    )
    .unwrap();
    let bytes = fs::metadata(&src).unwrap().len();
    let (ref_data, _, _) = packet_inventory(&h, &rows, rate, bytes).unwrap();
    for (key, value) in [
        ("pts", json!(1)),
        ("dts", json!(1)),
        ("duration", json!(39)),
        ("pos", json!(bytes + 1)),
        ("data_hash", json!("bad")),
        ("flags", json!("CD")),
        ("side_data_list", json!([{"side_data_type":"unknown"}])),
    ] {
        let mut corrupted = rows.clone();
        corrupted["packets"][1][key] = value;
        assert!(
            packet_inventory(&h, &corrupted, rate, bytes).is_err(),
            "{key}"
        );
    }
    let mut valid = rows.clone();
    valid["packets"][1]["data_hash"] = json!(format!("SHA256:{}", "0".repeat(64)));
    assert_ne!(
        packet_inventory(&h, &valid, rate, bytes).unwrap().0,
        ref_data
    );
    let mut short = rows.clone();
    short["packets"].as_array_mut().unwrap().pop();
    assert!(packet_inventory(&h, &short, rate, bytes).is_err());
    let fake=format!("#tb 0: 1/1000\n#dimensions 0: 96x64\n#codec_id 0: rawvideo\n#media_type 0: video\n#hash: SHA256\n0,0,0,40,9216,{}\n","0".repeat(64));
    assert!(parse_frames(&fake, &ref_data).is_err());
}

#[test]
fn cfr_midstream_sps_color_change_refuses_despite_correct_initial_avc_header() {
    let t = Temp::new();
    let a = t.path("a.mp4");
    let b = t.path("b.mp4");
    let changed = t.path("midstream.mp4");
    fixture(&a, 0, "1", "bt709");
    fixture(&b, 0, "1", "smpte170m");
    let concat = t.path("concat.txt");
    fs::write(&concat, "file 'a.mp4'\nfile 'b.mp4'\n").unwrap();
    let o = Command::new("ffmpeg")
        .args([
            "-v", "error", "-nostdin", "-f", "concat", "-safe", "0", "-i",
        ])
        .arg(&concat)
        .args(["-an", "-c:v", "copy", "-video_track_timescale", "1000"])
        .arg(&changed)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let header = certified_seek::probe(
        &changed,
        &["-show_streams", "-show_format"],
        HEADER_CAP,
        deadline().unwrap(),
    )
    .unwrap();
    let first = &header["streams"][0];
    assert_eq!(first["color_space"], "bt709");
    assert_eq!(first["avg_frame_rate"], "25/1");
    assert_eq!(first["nb_frames"], "200");
    let frames = certified_seek::probe(
        &changed,
        &[
            "-select_streams",
            "v:0",
            "-show_frames",
            "-show_entries",
            "frame=best_effort_timestamp,color_space",
        ],
        1 << 20,
        deadline().unwrap(),
    )
    .unwrap();
    assert_eq!(frames["frames"][99]["color_space"], "bt709");
    assert_eq!(frames["frames"][100]["color_space"], "smpte170m");
    let Err(e) = CertifiedCopy::prepare(&project(&changed, 8.)) else {
        panic!("midstream color interpretation change was misqualified")
    };
    assert!(e.contains("decoded source frame interpretation"), "{e}");
}
