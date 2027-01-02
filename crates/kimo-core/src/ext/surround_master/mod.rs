//! Authored offline 5.1 PCM delivery, distinct from export_audio_as' legacy
//! post-stereo upmix. Never reinterpret two mixed channels as six originals.
use super::kit::*;
use crate::audio::delivery_meter::Contract;
use crate::audio::surround_graph::{Gain, Graph, Input, Stage, MASTER};
use crate::model::{self, Project, Source, Track};
use kimo_fc_audio::channels::{pan51_matrix, Layout, Pan51};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::File,
    io::{BufReader, Read},
    path::Path,
    process::Command as Process,
    time::Duration,
};
mod bus;
mod convolution;
mod dynamics;
mod fold_down;
mod float_master;
mod multiband;
mod master_qc;
mod movie;
mod native_src;
mod native_pitch;
mod native_tape;
mod noise_restore;
mod spectral_repair;
mod spectral_source;
mod stem_import;
mod stems;
mod spatial;
mod split_mono;
mod waveform_repair;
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
    conformed_rates: &mut BTreeSet<u32>,
    tape_conform: bool,
    tape_report: &mut native_tape::Audit,
    pitch_conform: bool,
    pitch_report: &mut native_pitch::Audit,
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
        crate::media_pins::verify_asset(p,asset)?;
        // Retain the original clip clock for opted-in reverse/nonunity tape.
        // A split-edit view must not accidentally hide an unsupported edge.
        let tape_requested=tape_conform&&(c.speed!=1.||!matches!(c.time_mode,model::TimeMode::Normal));
        let (view, key_offset) = crate::audio::audio_view(c);
        // Ignore only geometrically disjoint clips on a cropped print. A
        // fractional/off-lattice edge touching the range must still refuse,
        // not disappear through legacy flooring. Continuous DSP passes use
        // the complete programme range here.
        if (tape_requested||pitch_conform)&&((view.start*48000.)>=range.end as f64||((view.start+view.duration)*48000.)<=range.start as f64){continue;}
        let tape=if tape_requested{Some(native_tape::Clock::new(c).map_err(|e|format!("clip {}: {e}",c.id))?)}else{None};
        let pitch=if pitch_conform {Some(native_pitch::Clock::new(c).map_err(|e|format!("clip {}: {e}",c.id))?)}else{None};
        let c = &*view;
        let (clip0,clip_end)=if let Some(clock)=pitch{(clock.start,clock.start.checked_add(clock.count).ok_or("pitch timeline end overflow")?)}else if let Some(clock)=tape{(clock.start,clock.start.checked_add(clock.count).ok_or("native tape end overflow")?)}else{(samples(c.start)?,samples(c.start+c.duration)?)};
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
                "fade_in_law",
                "fade_out_law",
                "fade_in_offset",
                "fade_out_offset",
                "lead",
                "tail",
            ] {
                v.as_object_mut().ok_or("invalid audio settings")?.remove(k);
            }
        }
        if (tape.is_none()&&pitch.is_none()&&(!matches!(c.time_mode, model::TimeMode::Normal)||c.speed!=1.))
            || c.time_remap.is_some()
            || c.speed_curve.is_some()
            || c.analytic_speed_curve.is_some()
            || au != neutral
        {
            return Err(format!("clip {}: native 5.1 requires unity-speed unless explicit tape_conform, neutral pan and no stereo processors; print unsupported remaps and effects to a 5.1 stem first",c.id));
        }
        let asset = p.assets.get(asset).ok_or("missing native surround asset")?;
        // The old direct picture reverse clock samples duration-local and
        // clamps the excluded endpoint. It duplicates the last picture and
        // drops the first on an aligned clip, while this native tape signal
        // correctly reverses every half-open PCM sample. Do not silently
        // publish that A/V mismatch. Explicit audio-only clips keep support;
        // the explicit verified half-open profile lifts this guard.
        let audio_only=c.props.get("audio_only").is_some_and(|q|q.base.is_finite()&&q.base>=0.5&&q.keys.is_empty()&&q.expr.is_empty());
        if tape.is_some_and(|clock|clock.reverse)&&asset.width>0&&!audio_only&&c.reverse_picture.is_none(){
            return Err(format!("clip {}: reverse native tape on picture-bearing media requires a verified half-open reverse picture clock; use an explicit audio-only clip or print a corrected A/V source first",c.id))
        }
        if c.reverse_picture.is_some(){crate::reverse_picture::validate_clip(p,c)?;}
        if let Some(clock)=pitch {
            if !audio_only||asset.width!=0||asset.height!=0 {
                return Err("native pitch_conform requires explicit audio-only media without picture".into());
            }
            let pin=p.editorial.pinned_media.get(&asset.id).ok_or("native pitch conform requires a reviewed full original-media pin")?;
            let original=crate::media_pins::resolved_original(p,asset)?;
            let n=last-first;
            let local=first-clip0;
            let mut reader=native_pitch::Reader::new(clock,&original,&pin.sha256,pin.bytes,dir,local,n)?;
            let source_rate=reader.rate;
            bus.add(first-range.start,n,m,6,|i|{
                let time=(local+i) as f64/48000.;
                let key=time-key_offset;
                let gain=track_gain
                    *(crate::keyframe::clamp_prop("volume",c.audio.volume.at(key))*c.audio.duck_gain.at(key)) as f32
                    *c.audio.fade_gain(time,c.duration);
                Ok(reader.next()?.map(|x|x*gain))
            })?;
            drop(reader);
            crate::media_pins::verify_asset(p,&asset.id)?;
            pitch_report.record(c,clock,source_rate,local,n)?;
            continue;
        }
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
        // A discontinuity must be located on the NATIVE sample lattice,
        // before converting to the programme clock.
        let rate = s["sample_rate"]
            .as_str()
            .and_then(|s| s.parse::<u32>().ok());
        let exact_clock = rate
            .zip(s["time_base"].as_str())
            .is_some_and(|(rate, tb)| native_src::source_clock(rate, tb));
        if !exact_clock
            || s["channels"] != 6
            || !matches!(s["channel_layout"].as_str(), Some("5.1" | "5.1(side)"))
            || !matches!(
                s["codec_name"].as_str(),
                Some("pcm_s16le" | "pcm_s24le" | "pcm_s32le" | "pcm_f32le" | "flac")
            )
        {
            return Err(format!("clip {}: native route needs declared 5.1/5.1(side) lossless PCM or FLAC at a supported native sample rate with a sample-accurate native source timebase; got {s}",c.id));
        }
        let rate = rate.ok_or("missing native sample rate")?;
        let n = last - first;
        let local = first - clip0;
        let tape_window=tape.map(|clock|clock.window(rate,local,n).map_err(|e|format!("clip {}: {e}",c.id))).transpose()?;
        let (end,filter)=if let Some(w)=tape_window{
            (w.end,native_src::tape_filter(rate,w.effective_rate,w.first,w.end)?)
        }else{
            let inp=samples(c.in_point)?.checked_add(local).ok_or("native in-point overflow")?;
            let end=inp.checked_add(n).ok_or("native end overflow")?;
            (end,native_src::filter(rate,inp,end)?)
        };
        let source_prefix_frames=if let Some(clock)=tape{
            let needed=(end as f64/1600.*clock.speed.max(1.)).ceil()+1.;
            if !needed.is_finite()||needed>=usize::MAX as f64{return Err("native tape origin pass clock overflow".into())}
            needed as usize
        }else{usize::try_from(end/1600+1).map_err(|_|"native origin pass clock overflow")?};
        // The source is disk-streamed, but its fixed read and summing blocks
        // must still fit the active session before decoding.
        crate::audio::reserve_audio(256 * 1024).map_err(|e| e.to_string())?;
        let raw = dir.join("native-surround.f32le");
        let mut cmd = Process::new("ffmpeg");
        // Preserve relative stream origins (the first audio packet can be
        // later than video). Hard-fill/drop timestamp discontinuities with
        // silence/sample removal, never time-stretch. Only non-48k sources
        // receive the high-quality rational SRC AFTER native-clock alignment.
        cmd.args([
            "-v",
            "error",
            "-nostdin",
            "-y",
            "-copyts",
            "-start_at_zero",
            "-i",
        ])
        .arg(&file)
        .args(["-map", "0:a:0", "-vn", "-af"])
        .arg(filter)
        .args(["-c:a", "pcm_f32le", "-f", "f32le"])
        .arg(&raw);
        crate::color::process::wait_command(
            &mut cmd,
            crate::color::process::encode_deadline(source_prefix_frames),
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
        crate::audio::reserve_audio(128 * 1024).map_err(|e| e.to_string())?;
        let mut f = BufReader::with_capacity(128 * 1024, f);
        let mut backwards=if tape.is_some_and(|clock|clock.reverse){Some(native_tape::Backwards::new(n)?)}else{None};
        bus.add(first - range.start, n, m, 6, |i| {
            let bytes=if let Some(reader)=&mut backwards{reader.read(&mut f)?}else{
                let mut bytes=[0u8;24];f.read_exact(&mut bytes).map_err(|e|e.to_string())?;bytes
            };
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
        if rate!=48000||tape_window.is_some_and(|w|w.effective_rate!=48000){conformed_rates.insert(rate);}
        if let (Some(clock),Some(w))=(tape,tape_window){tape_report.record(clock,c,rate,w)?;}
    }
    Ok(())
}
fn stereo_track(
    p: &Project,
    t: &Track,
    bus: &mut bus::Bus,
    m: &Matrix,
    motion: Option<&crate::audio::surround_graph::SpatialPan>,
    range: &std::ops::Range<u64>,
    spectral_exact:bool,
) -> Result<(), String> {
    let Some(example) = t.clips.first() else {
        return Ok(());
    };
    let mut q = p.clone();
    q.tracks = vec![t.clone()];
    q.tracks[0].solo = false;
    q.tracks[0].muted = false;
    // Keep uniquely keyed inner strip settings for nested sequence tracks.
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
    let last = range
        .end
        .min(crate::audio::snap_sample(end * 48000.).ceil() as u64);
    if last <= range.start {
        return Ok(());
    }
    let n = last - range.start;
    {
        let stem = if spectral_exact{crate::audio::mix_unmastered_spectral(&q,range.start as usize..last as usize)}
            else{crate::audio::mix_unmastered(&q,range.start as usize..last as usize)}.map_err(|e|e.to_string())?;
        if stem.len()
            != (n as usize)
                .checked_mul(2)
                .ok_or("stereo stem size overflow")?
        {
            return Err("stereo stem sample count mismatch".into());
        }
        if let Some(pan)=motion {
            let fixed=pan.keys.is_empty().then(||spatial::matrix(pan.mode,pan.pose));
            bus.add(0,n,&bus::IDENTITY,6,|i|{
                let matrix=fixed.unwrap_or_else(||spatial::matrix(pan.mode,pan.at(range.start+i)));
                let j=i as usize*2;
                spatial::frame(&matrix,stem[j],stem[j+1])
            })?;
        } else {
            bus.add(0, n, m, 2, |i| {
                let i = i as usize * 2;
                Ok([stem[i], stem[i + 1], 0., 0., 0., 0.])
            })?;
        }
    }
    Ok(())
}
const DESCRIPTION:&str="Export authored or explicitly routed 48 kHz 5.1 audio to 24-bit WAV/RF64. Omit routes to print the saved surround graph. Map stereo track signals or native lossless 5.1 (48 kHz or supported source rates conformed at high quality) to named speakers; sum before shared master processing. Speaker order FL FR FC LFE SL SR.";
fn potential_media(c: &model::Clip) -> bool {
    if c.audio.mute {
        return false;
    }
    match &c.source {
        Source::Media { .. } => true,
        Source::Precomp { tracks, .. } => tracks
            .iter()
            .filter(|t| !model::effective_mute(tracks, t))
            .any(|t| t.clips.iter().any(|clip| potential_media(clip))),
        _ => false,
    }
}
pub(crate) fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    run_print(ss, a, Print::Pcm24)
}
fn run_stems(ss: &mut Session, a: &Value) -> Result<Value, String> {
    run_print(ss, a, Print::StemPackage)
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Print { Pcm24, StemPackage, Float32 }
fn run_print(ss: &mut Session, a: &Value, mode: Print) -> Result<Value, String> {
    let stem_package = mode == Print::StemPackage;
    let p = &ss.project;
    if p.tracks.iter().flat_map(|t|&t.clips).any(|c|c.audio.tempo_conform.is_some()){
        return Err("clip-local tempo must be printed to ordinary audio before surround delivery (including one-shot routes)".into());
    }
    let dst = str_arg(a, "path")?;
    let ext = if stem_package { "tar" } else { "wav" };
    if !Path::new(dst)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
    {
        return Err(format!(
            "surround {} requires a .{ext} output",
            if stem_package { "stems" } else { "master" }
        ));
    }
    if stem_package && a.get("routes").is_some() {
        return Err(
            "stem export requires a saved surround graph; one-shot routes are not accepted".into(),
        );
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
    let delivery = a
        .get("delivery")
        .map(|v| {
            serde_json::from_value::<Contract>(v.clone())
                .map_err(|e| format!("invalid surround delivery contract: {e}"))
                .and_then(Contract::validate)
        })
        .transpose()?;
    let gain_db = finite(a.get("output_gain_db"), 0., -96., 0., "output_gain_db")?;
    // Omitting routes selects the saved graph. Passing routes is the older
    // one-shot form, not an implicit way to discard someone's saved submixes.
    let authored = a.get("routes").is_none();
    let graph: Graph = if authored {
        p.surround_mix
            .clone()
            .ok_or("provide routes or author a surround_mix first")?
    } else {
        if p.surround_mix.is_some() {
            return Err(
                "a surround graph is authored; omit routes to use it or clear it explicitly first"
                    .into(),
            );
        }
        serde_json::from_value(json!({"routes":a["routes"]}))
            .map_err(|e| format!("invalid surround routes: {e}"))?
    };
    let order = graph.validate(&p.tracks)?;
    if !authored&&graph.uses_pitch_conform(){return Err("native pitch_conform requires a saved surround graph; use set_surround_mix".into())}
    if !authored&&graph.uses_tape_conform(){return Err("native tape_conform requires a saved surround graph; use set_surround_mix".into())}
    if !authored && graph.uses_spatial() {
        return Err("moving spatial automation requires a saved surround graph; use set_surround_mix".into());
    }
    graph.validate_assets(&p.assets)?;
    let spectral_plan=if graph.uses_spectral_repair(){
        if !authored||overwrite||a.get("allow_unrouted").and_then(Value::as_bool)==Some(true) {
            return Err("spectral repair requires saved authored graph, create-only output and complete routed source provenance".into());
        }
        Some(spectral_source::Plan::new(p,&graph)?)
    }else{None};
    let request = if stem_package {
        Some(stems::Request::parse(a, &graph, range.start)?)
    } else {
        None
    };
    let include_master = request.as_ref().is_none_or(|r| r.include_master);
    if !include_master && delivery.as_ref().is_some_and(|d|d.mode==crate::audio::delivery_meter::Mode::PeakSafe) {
        return Err("peak_safe requires printing the final master, not just bus taps".into());
    }
    let float_time = if mode == Print::Float32 {
        Some(float_master::preflight(a, range.start, &delivery)?)
    } else { None };
    let mut seen = HashSet::new();
    let mut routes = Vec::new();
    for r in &graph.routes {
        seen.insert(r.track_id.as_str());
        let t = p
            .tracks
            .iter()
            .find(|t| t.id == r.track_id)
            .ok_or("missing routed track")?;
        let native = r.source == Input::Native5_1;
        let m = matrix(&serde_json::to_value(r).map_err(|e| e.to_string())?, native)?;
        routes.push((r, t, native, m));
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
    crate::audio::nested::check_native(
        p,
        routes
            .iter()
            .filter_map(|(r, t, native, _)| (*native && !r.stage.mute).then_some(*t)),
    )
    .map_err(|e| e.to_string())?;
    let n = range.end - range.start;
    // Range rendering with FIR support and limiter history must include the
    // actual program boundary. Static sums and dB key ramps are local.
    let has_memory = |s: &Stage| !s.inserts.is_empty() && !s.mute;
    // peak_safe uses one programme-wide gain for every crop, even when
    // all authored DSP is stateless. A crop cannot choose a higher gain.
    let continuous = delivery.as_ref().is_some_and(|d| d.mode == crate::audio::delivery_meter::Mode::PeakSafe)
        || graph.limiter_ceiling_db.is_some()
        || has_memory(&graph.master)
        || graph.buses.iter().any(|b| has_memory(&b.stage))
        || graph.routes.iter().any(|r| has_memory(&r.stage));
    let span = if continuous {
        0..crate::render::sample_clock::frame_span(0, total, p.fps).end as u64
    } else {
        range.clone()
    };
    let render = |draft: &str| {
        let path = Path::new(draft);
        let dir = path.parent().ok_or("no output stage")?;
        let snapshot=spectral_plan.as_ref().map(|plan|plan.snapshot(p,dir)).transpose()?;
        let live=p;
        let p=snapshot.as_ref().map_or(p,|s|&s.project);
        let frames = span.end - span.start;
        let result:Result<Value,String>=(|| {
        let relative = (range.start - span.start)..(range.end - span.start);
        let mut package = request
            .as_ref()
            .map(|r| stems::Package::new(r, path, relative.clone()))
            .transpose()?;
        let mut buses = BTreeMap::new();
        for id in graph
            .buses
            .iter()
            .map(|b| b.id.as_str())
            .chain(std::iter::once(MASTER))
        {
            buses.insert(id.to_owned(), bus::Bus::new(dir, frames)?);
        }
        let deliver = |src: &bus::Bus,
                       dest: &str,
                       sends: &[crate::audio::surround_graph::Send],
                       buses: &mut BTreeMap<String, bus::Bus>|
         -> Result<(), String> {
            src.send(
                buses
                    .get_mut(dest)
                    .ok_or("routing destination disappeared")?,
                &Gain::default(),
                span.start,
            )?;
            for send in sends {
                src.send(
                    buses
                        .get_mut(&send.bus)
                        .ok_or("send destination disappeared")?,
                    &send.gain,
                    span.start,
                )?;
            }
            Ok(())
        };
        let key_buses = graph.key_buses();
        let mut keys = BTreeMap::new();
        let mut conformed_rates = BTreeSet::new();
        let mut tape_report=native_tape::Audit::default();
        let mut pitch_report=native_pitch::Audit::default();
        for (r, t, native, m) in &routes {
            if model::effective_mute(&p.tracks, t) || r.stage.mute {
                continue;
            }
            // Fast neutral direct routes skip a redundant disk stem. A
            // nonneutral stage gets one six-channel pre-master per track.
            if r.bus == MASTER
                && r.sends.is_empty()
                && r.stage.inserts.is_empty()
                && r.stage.gain.unity()
                && r.stage.channel_gain_db == [0.; 6]
            {
                let dest = buses.get_mut(MASTER).unwrap();
                if *native {
                    native_track(p,t,dest,m,&span,dir,&mut conformed_rates,r.tape_conform,&mut tape_report,r.pitch_conform,&mut pitch_report)?;
                } else {
                    stereo_track(p, t, dest, m, r.spatial.as_ref(), &span,snapshot.is_some())?;
                }
            } else {
                let mut stem = bus::Bus::new(dir, frames)?;
                if *native {
                    native_track(p,t,&mut stem,m,&span,dir,&mut conformed_rates,r.tape_conform,&mut tape_report,r.pitch_conform,&mut pitch_report)?;
                } else {
                    stereo_track(p, t, &mut stem, m, r.spatial.as_ref(), &span,snapshot.is_some())?;
                }
                stem.process_project(&r.stage, span.start, dir, &keys, Some(p))?;
                deliver(&stem, &r.bus, &r.sends, &mut buses)?;
                stem.release()?;
            }
        }
        for &i in &order {
            let b = &graph.buses[i];
            let mut sub = buses.remove(&b.id).ok_or("submix disappeared")?;
            sub.process_project(&b.stage, span.start, dir, &keys, Some(p))?;
            if let Some(pkg) = &mut package {
                pkg.submix(b, &sub)?;
            }
            if !b.stage.mute && !b.detector_only {
                deliver(&sub, &b.bus, &b.sends, &mut buses)?;
            }
            if key_buses.contains(b.id.as_str()) {
                keys.insert(b.id.clone(), sub);
            } else {
                sub.release()?;
            }
        }
        let mut native_conform=native_src::report(&conformed_rates);
        if let Some(tapes)=tape_report.finish(){
            let report=native_conform.get_or_insert_with(||json!({"source_rates":[],"target_rate":48000}));
            report["tape_conform"]=tapes;
            report["tape_clock"] = json!("native source PTS alignment, exact effective sample rate, direct rational Kaiser SRC to 48k; explicit last-sample reverse, pitch changes with speed");
        }
        if let Some(pitches)=pitch_report.finish(){
            let report=native_conform.get_or_insert_with(||json!({"source_rates":[],"target_rate":48000}));
            report["pitch_conform"]=pitches;
        }
        let mut master = buses.remove(MASTER).ok_or("master disappeared")?;
        if let Some(pkg) = &mut package {
            pkg.master_input(&master)?;
        }
        let reference = dir.join("reference-master.wav");
        let final_report = if include_master {
            master.process_project(&graph.master, span.start, dir, &keys, Some(p))?;
            for (_, key) in keys {
                key.release()?;
            }
            if let Some(reference) = float_time {
                let mut result = float_master::write(master, path, relative, gain_db, graph.limiter_ceiling_db, reference, delivery.as_ref())?;
                result["path"] = json!(dst);
                result["start_frame"] = json!(f0);
                result["end_frame"] = json!(f1);
                result["start_sample"] = json!(range.start);
                result["unrouted_media_track_ids"] = json!(unrouted);
                if let Some(conform) = native_conform { result["native_rate_conform"] = conform; }
                return Ok(result);
            }
            let output: &Path = if package.is_some() { &reference } else { path };
            let (peak, large, report) = master.finish_delivery(
                output,
                10f64.powf(gain_db / 20.),
                relative,
                graph.limiter_ceiling_db,
                delivery.clone(),
            )?;
            let mut result = json!({"path":dst,"layout":"5.1(side)","channel_order":NAMES,"rate":48000,"bits":24,"container":if large{"RF64"}else{"WAVE"},
                "start_frame":f0,"end_frame":f1,"start_sample":range.start,"sample_frames":n,"sample_peak_per_channel":peak,"unrouted_media_track_ids":unrouted,"authored_graph":authored,"limiter_ceiling_db":graph.limiter_ceiling_db});
            if let Some(report) = report {
                result["delivery"] = json!(report);
            }
            if let Some(conform) = &native_conform {
                result["native_rate_conform"] = conform.clone();
            }
            if let Some(pkg) = &mut package {
                // The archive member has its own name and BWF-compatible
                // header. Report DSP/PCM measurements, not a fake file path.
                let mut info = result.clone();
                info.as_object_mut().unwrap().remove("path");
                info.as_object_mut().unwrap().remove("container");
                pkg.master(&reference, large, info)?;
                std::fs::remove_file(&reference).map_err(|e| e.to_string())?;
            }
            Some(result)
        } else {
            for (_, key) in keys {
                key.release()?;
            }
            master.release()?;
            None
        };
        if let Some(pkg) = package {
            let (manifest, archive_bytes) =
                pkg.finish(f0, f1, range.start, &unrouted, native_conform)?;
            Ok(
                json!({"path":dst,"archive":"tar","archive_bytes":archive_bytes,"manifest":manifest}),
            )
        } else {
            final_report.ok_or("missing surround master result".into())
        }
        })();
        let mut result:Value=result?;
        if let Some(s)=snapshot.as_ref(){
            // Every spectral export mode returns here, including FLOAT32's
            // early inner result; exact final rehash before staged publish.
            let plans=graph.spectral_repairs().map(|(kind,id,index,c)|{
                let mut row=spectral_repair::support(c,0,crate::render::sample_clock::frame_span(0,total,p.fps).end as u64)?;
                row["stage_kind"]=json!(kind);row["stage_id"]=json!(id);row["insert_index"]=json!(index);
                Ok(row)
            }).collect::<Result<Vec<Value>,String>>()?;
            let inputs=s.verify(live)?;
            result["spectral_repair"]=json!({"authored_support":plans,"source_pins":inputs,
                "private_exact_source_copies_verified":true,"live_source_pins_reverified":true,
                "full_programme_absolute_record_clock":true,"outside_support_insert_words_exact":true,
                "no_inferred_noise_mask":true});
        }
        Ok(result)
    };
    if overwrite {
        crate::render::staged_output::publish_completed(dst, render)
    } else {
        crate::render::staged_output::publish_new(dst, render)
    }
}

fn set_mix(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let graph = a.get("graph").ok_or("provide graph or null to clear")?;
    let g = if graph.is_null() {
        None
    } else {
        let g: Graph = serde_json::from_value(graph.clone())
            .map_err(|e| format!("invalid surround graph: {e}"))?;
        g.validate(&ss.project.tracks)?;
        g.validate_spectral_project(&ss.project)?;
        convolution::validate_graph(&ss.project, &g)?;
        Some(g)
    };
    ss.project.surround_mix = g;
    Ok(json!({"graph":ss.project.surround_mix}))
}
fn inspect_mix(ss: &mut Session, _: &Value) -> Result<Value, String> {
    let p = &ss.project;
    let ids = if let Some(g) = &p.surround_mix {
        g.validate_assets(&p.assets)?;
        g.validate(&p.tracks)?
            .iter()
            .map(|&i| g.buses[i].id.clone())
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    Ok(
        json!({"graph":p.surround_mix,"processing_order":ids,"layout":"5.1(side)","channel_order":NAMES,"sample_rate":48000}),
    )
}
fn inspect_ir(ss: &mut Session, a: &Value) -> Result<Value, String> {
    convolution::inspect(&ss.project, str_arg(a,"asset_id")?)
}
fn delivery_schema() -> Value {
    json!({
        "type":"object","additionalProperties":false,
        "description":"Optional actual PCM24 loudness and true-peak delivery contract. Analyze reports, verify refuses unmet targets, normalize_gain uses one verified post-master gain, peak_safe uses one non-boosting programme-wide verified crop-safe gain with an explicit true-peak ceiling.",
        "properties":{
            "mode":{"enum":["analyze","verify","normalize_gain","peak_safe"]},
            "target_lufs":{"type":"number","minimum":-69.9,"maximum":0},
            "max_true_peak_dbtp":{"type":"number","minimum":-24,"maximum":0},
            "tolerance_lu":{"type":"number","minimum":0.02,"maximum":2}
        }
    })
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
                ("delivery",delivery_schema()),
            ],
            &["path"],
        ),
        run,
    },
    Command{
        name:"export_surround_movie",
        description:"Export an authored 5.1 graph with a native lossless RGB16 picture in MOV or MKV. Explicit ffv1_flac_mkv (FFV1 RGB16, FLAC24 preserving 5.1(side)) or png_pcm_mov (PNG RGB48, PCM24 exact 48 kHz clock). Opaque display master; use an alpha/float interchange for those workflows. Exact frame range, shared audio sample span, verified decoded PCM24, picture packets, stream layouts, tags and timestamps before atomic publication. No legacy stereo, lossy audio or shortest-stream trimming. Optional native loudness contract and explicit unrouted-track permission.",
        mutates:false,
        schema:obj(vec![
            ("path",s("output .mkv or .mov, according to profile")),
            ("profile",json!({"type":"string","enum":["ffv1_flac_mkv","png_pcm_mov"]})),
            ("start_frame",json!({"type":"integer","minimum":0})),
            ("end_frame",json!({"type":"integer","minimum":1})),
            ("output_gain_db",n("surround master only, -96..0 dB")),
            ("delivery",delivery_schema()),
            ("allow_unrouted",json!({"type":"boolean"})),
            ("overwrite",json!({"type":"boolean"})),
        ],&["path","profile"]),
        run:movie::run
    },
    Command{
        name:"export_surround_fold_down",
        description:"Print an explicit stereo or mono compatibility master from the authored final 5.1 PCM24. ITU-R BS.775-3 Table 2 matrix, no LFE, no legacy stereo mixer or automatic limiter. Exact sample range, source and delivered PCM SHA256, measured actual output loudness/true peak, optional strict verification and explicit gain. Fail closed on overload or unmet verified targets; source delivery can normalize the native master separately.",
        mutates:false,
        schema:{let mut schema=obj(vec![
            ("path",s("output .wav file")),
            ("layout",json!({"type":"string","enum":["stereo","mono"]})),
            ("start_frame",json!({"type":"integer","minimum":0})),
            ("end_frame",json!({"type":"integer","minimum":1})),
            ("source_gain_db",json!({"type":"number","minimum":-96,"maximum":0,"description":"gain applied to the native 5.1 master"})),
            ("source_delivery",delivery_schema()),
            ("output_gain_db",json!({"type":"number","minimum":-96,"maximum":0,"description":"common post-fold-down gain; refuse clipping"})),
            ("delivery",{let mut rule=delivery_schema();rule["properties"]["mode"]=json!({"enum":["analyze","verify"]});rule["description"]=json!("Measure the actual mono/stereo PCM24, or strictly verify requested limits. Explicit output_gain_db only; no automatic normalization.");rule}),
            ("allow_unrouted",json!({"type":"boolean"})),
            ("overwrite",json!({"type":"boolean"})),
        ],&["path","layout"]);schema["additionalProperties"]=json!(false);schema},
        run:fold_down::run
    },
    Command{
        name:"export_surround_stems",
        description:"Export selected authored surround bus taps in one atomic TAR package. Exact six-channel float32 WAVE/RF64 with BWF-compatible time-reference and routing manifest; optional pre-master sum and PCM24 master. Taps may overlap through sends, and detector-only keys are not audible. Crops preserve full DSP state. Omit include_master to print final master too.",
        mutates:false,
        schema:obj(vec![
            ("path",s("output .tar file (same-volume staged publication)")),
            ("buses",json!({"type":"array","items":{"type":"string"},"maxItems":16,"uniqueItems":true,"description":"selected named post-fader submix IDs"})),
            ("master_input",json!({"type":"boolean","default":false,"description":"also capture exact sum before master inserts, faders and limiter"})),
            ("include_master",json!({"type":"boolean","default":true,"description":"also print final PCM24 master; false permits only float taps"})),
            ("max_archive_bytes",json!({"oneOf":[{"type":"integer","minimum":1},{"type":"string","pattern":"^[0-9]{1,20}$"}],"description":"optional exact TAR output byte limit, excluding DSP working spools; decimal string for large sizes"})),
            ("timeline_origin_samples",json!({"oneOf":[{"type":"integer","minimum":0,"maximum":4147199999u64},{"type":"string","pattern":"^[0-9]{1,10}$"}],"description":"project timecode-origin sample at 48 kHz, default 0; use a decimal string for large offsets; exported first sample must be within one day"})),
            ("start_frame",json!({"type":"integer","minimum":0})),
            ("end_frame",json!({"type":"integer","minimum":1})),
            ("output_gain_db",n("master only, -96..0 dB")),
            ("delivery",delivery_schema()),
            ("allow_unrouted",json!({"type":"boolean"})),
            ("overwrite",json!({"type":"boolean"})),
        ],&["path"]),
        run:run_stems
    },
    split_mono::command(),
    float_master::command(),
    master_qc::command(),
    Command{
        name:"inspect_surround_stems",
        description:"Inspect an authored Kimo surround stem TAR and validate its actual WAVE/BWF headers. Reports sample-reference alignment and every named tap; no files imported, and PCM payloads are checked only upon selected import.",
        mutates:false,
        schema:obj(vec![("path",s("existing Kimo stem .tar file"))],&["path"]),
        run:stem_import::inspect
    },
    Command{
        name:"import_surround_stems",
        description:"Import selected Kimo stem files with exact BWF time-reference alignment. Safely stream native float32 or PCM24 into durable assets; by default place sample-aligned audio clips on separate muted tracks, never automatically summing taps or changing the surround graph. Select explicit filenames from inspect_surround_stems. Undo is one project edit; asset files remain for redo.",
        mutates:true,
        schema:obj(vec![
            ("path",s("existing Kimo stem .tar file")),
            ("members",json!({"type":"array","items":{"type":"string"},"minItems":1,"maxItems":18,"uniqueItems":true})),
            ("place_tracks",json!({"type":"boolean","default":true,"description":"false imports assets only; true creates exact sample-aligned muted tracks"})),
            ("project_origin_samples",json!({"oneOf":[{"type":"integer","minimum":0,"maximum":4147199999u64},{"type":"string","pattern":"^[0-9]{1,10}$"}],"description":"destination programme time-reference origin; default original package origin, decimal string for larger samples"})),
            ("max_import_bytes",json!({"oneOf":[{"type":"integer","minimum":1},{"type":"string","pattern":"^[0-9]{1,20}$"}],"description":"optional selected extracted WAV byte limit"})),
        ],&["path","members"]),
        run:stem_import::import
    },
    Command{
        name:"inspect_surround_ir",
        description:"Inspect a registered native room impulse-response WAVE and return an exact SHA256-pinned convolution insert. Accepts mono or declared 5.1(side) PCM16/24/32 or float32 at 48 kHz, up to eight seconds. No normalization, resampling or onset inference.",
        mutates:false,
        schema:obj(vec![("asset_id",s("registered impulse-response WAVE asset ID"))],&["asset_id"]),
        run:inspect_ir
    },
    Command{
        name:"set_surround_mix",description:"Atomically author or clear a persisted discrete 5.1 print graph. Typed stereo/native ingress, explicit native tape_conform for supported constant pitch-changing and reverse playback or native pitch_conform for bounded pitch-preserving film rates, sample-clock horizontal spatial object panning on stereo routes, named submixes, post-fader sends, absolute-sample dB gain keys, per-speaker trims, compensated FIR, linked compressor/sidechain, learned noise-print restoration, pinned IR convolution, explicit waveform repair, editable absolute-clock spectral repair brushes and multiband linked dynamics inserts, one optional linked limiter. Reject feedback and invalid track/bus references. Omit routes at export_surround_master to print it. Legacy stereo routes are independent.",
        mutates:true,
        schema:obj(vec![("graph",serde_json::from_str(include_str!("graph.schema.json")).expect("built-in surround graph schema"))],&["graph"]),
        run:set_mix
    },
    Command{
        name:"inspect_surround_mix",description:"Inspect persisted discrete surround graph and validated submix processing order.",
        mutates:false,schema:obj(vec![],&[]),run:inspect_mix
    }]
}
