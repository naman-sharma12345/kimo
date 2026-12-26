//! Authored offline 5.1 PCM delivery, distinct from export_audio_as' legacy
//! post-stereo upmix. Never reinterpret two mixed channels as six originals.
use super::kit::*;
use crate::model::{self, Project, Source, Track};
use kimo_fc_audio::channels::{pan51_matrix, Layout, Pan51};
use std::{
    collections::HashSet,
    fs::File,
    io::{BufReader, Read},
    path::Path,
    process::Command as Process,
    time::Duration,
};
mod bus;
const NAMES: [&str; 6] = ["FL", "FR", "FC", "LFE", "SL", "SR"];
type Matrix = [[f32; 6]; 6];

fn finite(v: Option<&Value>, default: f64, lo: f64, hi: f64, label: &str) -> Result<f64, String> {
    let n = match v {
        None => default,
        Some(x) => x
            .as_f64()
            .ok_or_else(|| format!("{label} must be numeric"))?,
    };
    if !n.is_finite() || !(lo..=hi).contains(&n) {
        return Err(format!("{label} must be in {lo}..{hi}"));
    }
    Ok(n)
}
fn matrix(route: &Value, native: bool) -> Result<Matrix, String> {
    let n = if native { 6 } else { 2 };
    let mut m = [[0.; 6]; 6];
    if let Some(map) = route.get("map") {
        if route.get("pan").is_some() {
            return Err("choose either map or pan".into());
        }
        let map = map
            .as_array()
            .filter(|v| v.len() == n)
            .ok_or_else(|| format!("map must contain exactly {n} output speaker names or nulls"))?;
        for (i, s) in map.iter().enumerate() {
            if s.is_null() {
                continue;
            }
            let r = NAMES
                .iter()
                .position(|nm| s.as_str() == Some(*nm))
                .ok_or("unknown 5.1 speaker; use FL FR FC LFE SL SR or null")?;
            m[r][i] = 1.;
        }
    } else if let Some(p) = route.get("pan") {
        let o = p.as_object().ok_or("pan must be an object")?;
        if o.keys()
            .any(|k| !matches!(k.as_str(), "x" | "y" | "center" | "lfe"))
        {
            return Err("unknown surround pan field".into());
        }
        let p = Pan51 {
            x: finite(p.get("x"), 0., -1., 1., "pan.x")? as f32,
            y: finite(p.get("y"), 1., -1., 1., "pan.y")? as f32,
            center: finite(p.get("center"), 1., 0., 1., "pan.center")? as f32,
            lfe: finite(
                p.get("lfe"),
                if native { 1. } else { 0. },
                0.,
                1.,
                "pan.lfe",
            )? as f32,
        };
        for (r, row) in pan51_matrix(
            if native {
                Layout::Surround51
            } else {
                Layout::Stereo
            },
            p,
        )
        .iter()
        .enumerate()
        {
            m[r][..n].copy_from_slice(row)
        }
    } else {
        for (i, row) in m.iter_mut().enumerate().take(n) {
            row[i] = 1.;
        }
    }
    Ok(m)
}
fn samples(t: f64) -> Result<u64, String> {
    let v = t * 48000.;
    if !v.is_finite() || v < 0. || v >= usize::MAX as f64 / 24. {
        return Err("invalid or oversized 5.1 source/timeline clock".into());
    }
    let r = v.round();
    Ok(if (r - v).abs() <= 8. * f64::EPSILON * v.max(1.) {
        r
    } else {
        v.floor()
    } as u64)
}
fn native_track(
    p: &Project,
    t: &Track,
    bus: &mut bus::Bus,
    m: &Matrix,
    range: &std::ops::Range<u64>,
    dir: &Path,
) -> Result<(), String> {
    let strip = p.track_mix.get(&t.id);
    if strip.is_some_and(|s| s.pan != 0. || !s.effects.is_empty()) {
        return Err(format!("track {}: native 5.1 cannot apply stereo strip pan/inserts; print the processing first",t.id));
    }
    let track_gain = 10f64.powf(strip.map_or(0., |s| s.gain_db) / 20.) as f32;
    for c in &t.clips {
        let Source::Media { asset } = &c.source else {
            continue;
        };
        if c.audio.mute {
            continue;
        }
        let (view, key_offset) = crate::audio::audio_view(c);
        let c = &*view;
        let clip0 = samples(c.start)?;
        let clip_end = samples(c.start + c.duration)?;
        let first = clip0.max(range.start);
        let last = clip_end.min(range.end);
        if first >= last {
            continue;
        }
        // Picture transforms are irrelevant to this audio route (an audio-only
        // clip, for example, deliberately has opacity 0). Fail closed on any
        // nondefault audio processor outside the scalar-envelope whitelist.
        let mut au = serde_json::to_value(&c.audio).map_err(|e| e.to_string())?;
        let mut neutral =
            serde_json::to_value(model::Audio::default()).map_err(|e| e.to_string())?;
        for v in [&mut au, &mut neutral] {
            for k in [
                "volume",
                "duck_gain",
                "fade_in",
                "fade_out",
                "fade_curve",
                "fade_in_offset",
                "fade_out_offset",
                "lead",
                "tail",
            ] {
                v.as_object_mut().ok_or("invalid audio settings")?.remove(k);
            }
        }
        if !matches!(c.time_mode, model::TimeMode::Normal)
            || c.speed != 1.
            || c.time_remap.is_some()
            || c.speed_curve.is_some()
            || c.analytic_speed_curve.is_some()
            || au != neutral
        {
            return Err(format!("clip {}: native 5.1 requires unity-speed, neutral pan and no stereo processors; print remaps and effects to a 5.1 stem first",c.id));
        }
        let asset = p.assets.get(asset).ok_or("missing native surround asset")?;
        let file = p.resolve(&asset.path);
        let hdr = capture(
            Process::new("ffprobe")
                .args([
                    "-v",
                    "error",
                    "-select_streams",
                    "a:0",
                    "-show_entries",
                    "stream=codec_name,channels,channel_layout,sample_rate,time_base",
                    "-of",
                    "json",
                ])
                .arg(&file),
            64 * 1024,
            Duration::from_secs(20),
        )?;
        let info: Value = serde_json::from_slice(&hdr).map_err(|e| e.to_string())?;
        let s = &info["streams"][0];
        // Coarser containers cannot unambiguously place a discontinuity on
        // this sample grid. Do not create artificial one-sample corrections
        // from per-packet timestamp rounding.
        let exact_clock = s["time_base"]
            .as_str()
            .and_then(|v| v.split_once('/'))
            .and_then(|(n, d)| {
                let n = n.parse::<u64>().ok()?.checked_mul(48000)?;
                let d = d.parse::<u64>().ok()?;
                Some(n > 0 && d >= n && d % n == 0)
            })
            .unwrap_or(false);
        if !exact_clock
            || s["channels"] != 6
            || s["sample_rate"] != "48000"
            || !matches!(s["channel_layout"].as_str(), Some("5.1" | "5.1(side)"))
            || !matches!(
                s["codec_name"].as_str(),
                Some("pcm_s16le" | "pcm_s24le" | "pcm_s32le" | "pcm_f32le" | "flac")
            )
        {
            return Err(format!("clip {}: native route needs declared 48 kHz 5.1/5.1(side) lossless PCM or FLAC with a sample-accurate source timebase; got {s}",c.id));
        }
        let n = last - first;
        let local = first - clip0;
        let inp = samples(c.in_point)?
            .checked_add(local)
            .ok_or("native in-point overflow")?;
        let end = inp.checked_add(n).ok_or("native end overflow")?;
        let raw = dir.join("native-surround.f32le");
        let mut cmd = Process::new("ffmpeg");
        // Preserve relative stream origins (the first audio packet can be
        // later than video). Hard-fill/drop timestamp discontinuities with
        // silence/sample removal, never time-stretch or resample the stem.
        cmd.args(["-v", "error", "-nostdin", "-y", "-copyts", "-start_at_zero", "-i"])
            .arg(&file)
            .args(["-map", "0:a:0", "-vn", "-af"])
            .arg(format!("aresample=48000:async=1:min_comp=0.00001:min_hard_comp=0.00001:first_pts=0,atrim=start_sample={inp}:end_sample={end}"))
            .args(["-c:a", "pcm_f32le", "-f", "f32le"])
            .arg(&raw);
        crate::color::process::wait_command(
            &mut cmd,
            crate::color::process::encode_deadline((n / 1600 + 1) as usize),
        )?;
        let f = File::open(&raw).map_err(|e| e.to_string())?;
        if f.metadata().map_err(|e| e.to_string())?.len()
            != n.checked_mul(24).ok_or("native byte count overflow")?
        {
            return Err(format!(
                "{}: decoded sample count differs from requested source span",
                c.id
            ));
        }
        let mut f = BufReader::with_capacity(128 * 1024, f);
        bus.add(first - range.start, n, m, 6, |i| {
            let mut bytes = [0u8; 24];
            f.read_exact(&mut bytes).map_err(|e| e.to_string())?;
            let time = (local + i) as f64 / 48000.;
            let key = time - key_offset;
            let gain = track_gain
                * (crate::keyframe::clamp_prop("volume", c.audio.volume.at(key))
                    * c.audio.duck_gain.at(key)) as f32
                * c.audio.fade_gain(time, c.duration);
            Ok(std::array::from_fn(|k| {
                f32::from_le_bytes(bytes[k * 4..k * 4 + 4].try_into().unwrap()) * gain
            }))
        })?;
        drop(f);
        std::fs::remove_file(raw).map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn stereo_track(
    p: &Project,
    t: &Track,
    bus: &mut bus::Bus,
    m: &Matrix,
    range: &std::ops::Range<u64>,
) -> Result<(), String> {
    let Some(example) = t.clips.first() else {
        return Ok(());
    };
    let mut q = p.clone();
    q.tracks = vec![t.clone()];
    q.tracks[0].solo = false;
    q.tracks[0].muted = false;
    q.track_mix.retain(|id, _| id == &t.id);
    // duration() is defined by picture edges. Isolating a stem must not move
    // the program's end, or its final L-cut tail and processor state vanish.
    // The muted zero-duration marker is private to this rendering snapshot;
    // keeping it on the SAME track also survives per-strip mixer isolation.
    let end = p.duration();
    if q.duration() < end {
        let mut anchor = (**example).clone();
        anchor.start = end;
        anchor.duration = 0.;
        anchor.audio.mute = true;
        q.tracks[0].clips.push(std::sync::Arc::new(anchor));
    }
    let last = range.end.min((end * 48000.).ceil() as u64);
    if last <= range.start {
        return Ok(());
    }
    let n = last - range.start;
    if let Some(stem) = crate::audio::mix_for_studio(&q, range.start as usize..last as usize)? {
        if stem.len()
            != (n as usize)
                .checked_mul(2)
                .ok_or("stereo stem size overflow")?
        {
            return Err("stereo stem sample count mismatch".into());
        }
        bus.add(0, n, m, 2, |i| {
            let i = i as usize * 2;
            Ok([stem[i], stem[i + 1], 0., 0., 0., 0.])
        })?;
    }
    Ok(())
}
const DESCRIPTION:&str="Export explicitly routed 48 kHz 5.1 audio to 24-bit WAV/RF64. Route stereo track mixes or plain native lossless 5.1 clips to named speakers or a surround panner. Speaker order FL FR FC LFE SL SR; unlike an upmix, native channels remain discrete.";
fn potential_media(c: &model::Clip) -> bool {
    if c.audio.mute {
        return false;
    }
    match &c.source {
        Source::Media { .. } => true,
        Source::Precomp { tracks } => tracks
            .iter()
            .filter(|t| !model::effective_mute(tracks, t))
            .any(|t| t.clips.iter().any(|clip| potential_media(clip))),
        _ => false,
    }
}
fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let p = &ss.project;
    let dst = str_arg(a, "path")?;
    if !Path::new(dst)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
    {
        return Err("surround master requires a .wav output".into());
    }
    let overwrite = a.get("overwrite").map_or(Ok(false), |v| {
        v.as_bool().ok_or("overwrite must be boolean")
    })?;
    if Path::new(dst).exists() && !overwrite {
        return Err("output exists; pass overwrite:true to replace it".into());
    }
    if p.master_speech_level > 0. {
        return Err("program-wide stereo speech levelling is not a discrete surround bus processor; print it to stems first".into());
    }
    if !p.fps.is_finite() || p.fps <= 0. {
        return Err("invalid project fps".into());
    }
    let total = (p.duration() * p.fps).round() as usize;
    let frame = |name: &str, def: usize| -> Result<usize, String> {
        match a.get(name) {
            None => Ok(def),
            Some(v) => v
                .as_u64()
                .and_then(|u| usize::try_from(u).ok())
                .ok_or_else(|| format!("{name} must be a nonnegative integer")),
        }
    };
    let f0 = frame("start_frame", 0)?;
    let f1 = frame("end_frame", total)?;
    if f0 >= f1 || f1 > total {
        return Err(format!("choose a nonempty frame range within [0,{total}]"));
    }
    let samples = crate::render::sample_clock::frame_span(f0, f1, p.fps);
    let range = samples.start as u64..samples.end as u64;
    let gain_db = finite(a.get("output_gain_db"), 0., -96., 0., "output_gain_db")?;
    let list = a["routes"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 128)
        .ok_or("routes must contain 1..128 track routes")?;
    let mut seen = HashSet::new();
    let mut routes = vec![];
    for r in list {
        let keys = r.as_object().ok_or("route must be an object")?.keys();
        if keys
            .into_iter()
            .any(|k| !matches!(k.as_str(), "track_id" | "source" | "map" | "pan"))
        {
            return Err("unknown surround route field".into());
        }
        let id = str_arg(r, "track_id")?;
        if !seen.insert(id) {
            return Err(format!("duplicate track route {id}"));
        }
        let t = p
            .tracks
            .iter()
            .find(|t| t.id == id)
            .ok_or_else(|| format!("no such track: {id}"))?;
        let native = match str_arg(r, "source")? {
            "native_5_1" => true,
            "stereo_mix" => false,
            _ => return Err("source must be native_5_1 or stereo_mix".into()),
        };
        if !model::effective_mute(&p.tracks, t)
            && t.clips
                .iter()
                .any(|c| matches!(c.source, Source::Precomp { .. }) && potential_media(c))
        {
            return Err(format!("track {id} has a nested composition with media; ungroup or print its audio before routing a discrete master"));
        }
        routes.push((t, native, matrix(r, native)?));
    }
    let unrouted: Vec<&str> = p
        .tracks
        .iter()
        .filter(|t| {
            !seen.contains(t.id.as_str())
                && !model::effective_mute(&p.tracks, t)
                && t.clips.iter().any(|c| potential_media(c))
        })
        .map(|t| t.id.as_str())
        .collect();
    let omit = a.get("allow_unrouted").map_or(Ok(false), |v| {
        v.as_bool().ok_or("allow_unrouted must be boolean")
    })?;
    if !unrouted.is_empty() && !omit {
        return Err(format!(
            "unrouted media tracks: {}; map them or explicitly set allow_unrouted:true",
            unrouted.join(", ")
        ));
    }
    let n = range.end - range.start;
    let render = |draft: &str| {
        let path = Path::new(draft);
        let dir = path.parent().ok_or("no output stage")?;
        let mut bus = bus::Bus::new(dir, n)?;
        for (t, native, m) in &routes {
            if model::effective_mute(&p.tracks, t) {
                continue;
            }
            if *native {
                native_track(p, t, &mut bus, m, &range, dir)?
            } else {
                stereo_track(p, t, &mut bus, m, &range)?
            }
        }
        bus.finish(path, 10f64.powf(gain_db / 20.))
    };
    let (peak, large) = if overwrite {
        crate::render::staged_output::publish_completed(dst, render)
    } else {
        crate::render::staged_output::publish_new(dst, render)
    }?;
    Ok(
        json!({"path":dst,"layout":"5.1(side)","channel_order":NAMES,"rate":48000,"bits":24,"container":if large{"RF64"}else{"WAVE"},
        "start_frame":f0,"end_frame":f1,"start_sample":range.start,"sample_frames":n,"sample_peak_per_channel":peak,"unrouted_media_track_ids":unrouted}),
    )
}
pub fn commands() -> Vec<Command> {
    vec![Command {
        name: "export_surround_master",
        description: DESCRIPTION,
        mutates: false,
        schema: obj(
            vec![
                ("path", s("24-bit PCM .wav output")),
                (
                    "routes",
                    serde_json::from_str(include_str!("routes.schema.json"))
                        .expect("built-in surround routes schema"),
                ),
                ("start_frame", json!({"type":"integer","minimum":0})),
                ("end_frame", json!({"type":"integer","minimum":1})),
                (
                    "output_gain_db",
                    n("post-routing trim, -96..0 dB; refuse clipping"),
                ),
                ("allow_unrouted", json!({"type":"boolean"})),
                ("overwrite", json!({"type":"boolean"})),
            ],
            &["path", "routes"],
        ),
        run,
    }]
}
