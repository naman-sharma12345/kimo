//! MCP tools for captions, audio mixing and multicam editing.
use super::kit::*;
use crate::{
    editorial::*,
    keyframe::{Ease, Prop},
    model::*,
};
use std::collections::BTreeSet;
fn existing(ss: &mut Session, name: &str, a: &Value) -> Result<Value, String> {
    let c = crate::commands::find_command(name).ok_or("missing existing tool")?;
    (c.run)(ss, a)
}
fn finite(a: &Value, k: &str, d: f64, lo: f64, hi: f64) -> Result<f64, String> {
    let v = match a.get(k) {
        Some(v) => v.as_f64().ok_or(format!("{k} must be numeric"))?,
        None => d,
    };
    if !v.is_finite() || v < lo || v > hi {
        return Err(format!("{k} must be {lo}..{hi}"));
    }
    Ok(v)
}
fn ids(a: &Value, k: &str) -> Result<Vec<String>, String> {
    let v = a[k].as_array().ok_or(format!("{k} array required"))?;
    let x: Vec<String> = v
        .iter()
        .map(|v| {
            v.as_str()
                .map(String::from)
                .ok_or("string IDs required".into())
        })
        .collect::<Result<_, String>>()?;
    if x.is_empty() || x.iter().collect::<BTreeSet<_>>().len() != x.len() {
        return Err("nonempty unique IDs required".into());
    }
    Ok(x)
}
fn get<'a>(ss: &'a mut Session, a: &Value) -> Result<&'a mut Clip, String> {
    let id = str_arg(a, "clip_id")?;
    if ss
        .project
        .tracks
        .iter()
        .any(|t| t.locked && t.clips.iter().any(|c| c.id == id))
    {
        return Err("clip is on a locked track".into());
    }
    ss.project.find_clip_mut(id).ok_or("no such clip".into())
}
/// `w`, `h`: canvas size. The wrap width is 1.65 x the height (a 16:9 frame's lower third); on a canvas narrower than that
/// (9:16, 1:1, 4:3) it is 90% of the width, so a long cue wraps inside the frame instead of running off both edges.
fn style(c: &mut Clip, name: &str, a: &Value, w: f64, h: f64) -> Result<(), String> {
    // type scales with the short side (on 16:9 that is the height, as before); on a tall canvas the cue sits a quarter of
    // the height below centre, clear of the bottom band phone apps cover with their own buttons and text
    let s = h.min(w) * if h > w * 1.05 { 1.25 } else { 1.0 }; // vertical: a quarter larger, read on a phone
    let (size, col, stroke, bg) = match name {
        // white semibold with a soft shadow (no outline); the same on a soft dark box; a warm (not sign-paint) yellow
        "subtitle" => (s * 0.051, [1.; 3], 0., None),
        "boxed" => (s * 0.049, [1.; 3], 0., Some([0., 0., 0., 0.62])),
        "yellow" => (s * 0.054, [1., 0.86, 0.42], 0., None),
        _ => return Err("style must be subtitle|boxed|yellow".into()),
    };
    let size = finite(a, "size", size, 1., 1000.)?;
    let y = finite(a, "y", if h > w { h * 0.25 } else { h * 0.35 }, -h, h)?;
    if let Source::Text {
        size: s,
        color,
        stroke_width,
        shadow,
        ..
    } = &mut c.source
    {
        *s = size;
        *color = col;
        *stroke_width = stroke;
        *shadow = if bg.is_none() { (size * 0.035).round() } else { 0.0 };
    } else {
        return Err("not a text caption".into());
    }
    c.props.insert("y".into(), Prop::new(y));
    let fx = c.text_fx.get_or_insert_with(Default::default);
    fx.bg = bg;
    fx.weight = 600.0;
    // legibility from a soft shadow (or the box), scaled with the frame like the type itself
    if bg.is_none() { fx.shadow_blur = (14.0 * h.min(w) / 1080.0).max(2.0); fx.shadow_opacity = 0.62; } else { fx.shadow_blur = 0.0; fx.shadow_opacity = 0.0; fx.bg_pad = (size * 0.42).round(); fx.bg_radius = (size * 0.28).round(); }
    let wrap_target = if h * 1.65 > w { w * 0.9 } else { h * 1.65 };
    // A background box's own visible pill is the text plus bg_pad on every side (text.rs's render_text draws
    // it that way); without allowing for that here the wrap width was sized for the bare glyphs and a boxed
    // cue's actual drawn pill ran past a real side margin, corners clipped by the canvas -- the same shape of
    // bug fixed in auto_captions.rs's own build() for freshly-created captions, except this is the SEPARATE
    // styling path set_caption_style/add_caption_cues/add_captions go through, which needed the same fix.
    fx.box_width = if bg.is_some() { (wrap_target - 2.0 * fx.bg_pad).max(0.3 * w) } else { wrap_target };
    Ok(())
}
/// The caption font when none is named: Inter (bundled with kimo), the same on every OS. kimo's lookup falls back to
/// the system sans only if the bundled fonts are missing.
fn default_caption_font() -> Value { json!(crate::text::resolve_font_info("Inter").0) }
fn add_captions_inner(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let tid = str_arg(a, "track_id")?.to_string();
    if !ss.project.tracks.iter().any(|t| t.id == tid && !t.locked) {
        return Err("missing or locked track".into());
    }
    let source = str_arg(a, "source")?;
    let mut path = str_arg(a, "path")?.to_string();
    if source == "transcribe" {
        let out = str_arg(a, "out_srt")?;
        existing(
            ss,
            "transcribe",
            &json!({"path":path,"out_srt":out,"model":a.get("model").cloned().unwrap_or(json!("base"))}),
        )?;
        path = out.into();
    } else if source != "srt" {
        return Err("source must be srt|transcribe".into());
    }
    // Validate SRT before using the already-shipped importer. No silent skipped cues.
    let txt = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let normalized = txt.trim_start_matches('\u{feff}').replace('\r', "");
    let mut count = 0;
    for block in normalized.split("\n\n").filter(|s| !s.trim().is_empty()) {
        let ls: Vec<_> = block.lines().collect();
        let i = ls
            .iter()
            .position(|l| l.contains("-->"))
            .ok_or("caption cue lacks timing")?;
        let p: Vec<_> = ls[i].split("-->").collect();
        if p.len() != 2 {
            return Err("invalid timing delimiter".into());
        }
        let st = parse_time(p[0])?;
        let en = parse_time(p[1])?;
        if en <= st || ls[i + 1..].is_empty() {
            return Err("caption cue needs positive duration and text".into());
        }
        count += 1;
    }
    if count == 0 {
        return Err("no SRT cues".into());
    }
    let result = existing(
        ss,
        "import_srt",
        &json!({"track_id":tid,"path":path,"font":a.get("font").cloned().unwrap_or_else(default_caption_font)}),
    )?;
    let clips: Vec<String> = result["clip_ids"]
        .as_array()
        .ok_or("importer returned no clip_ids")?
        .iter()
        .map(|v| v.as_str().unwrap().into())
        .collect();
    let name = a["style"].as_str().unwrap_or("subtitle");
    let (w, h) = (ss.project.width as f64, ss.project.height as f64);
    for id in &clips {
        style(ss.project.find_clip_mut(id).unwrap(), name, a, w, h)?;
    }
    let id = ss.project.gen_id("captions");
    ss.project.editorial.captions.insert(
        id.clone(),
        CaptionGroup {
            track_id: tid,
            clips: clips.clone(),
            style: name.into(),
            burn_in: true,
            transcript_id: None,
        },
    );
    Ok(json!({"caption_id":id,"clip_ids":clips,"count":count}))
}
/// add_caption_cues: the cues written inline ([{start, end, text}], seconds), for an agent that has words but no file tools.
/// Each cue is checked (finite, end after start, text, no overlap with the cue before), then the cues go through the same SRT
/// validation, importer and style presets as add_captions; nothing is kept on disk.
fn add_caption_cues_inner(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let cues = a.get("cues").and_then(|v| v.as_array()).ok_or("cues: an array of {start, end, text} (seconds) is required")?;
    if cues.is_empty() { return Err("cues is empty: give at least one {start, end, text}".into()); }
    let stamp = |t: f64| { let ms = (t * 1000.0).round() as u64; format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000) };
    let (mut srt, mut prev_end) = (String::new(), f64::NEG_INFINITY);
    for (i, q) in cues.iter().enumerate() {
        let num = |k: &str| q.get(k).and_then(|v| v.as_f64()).filter(|v| v.is_finite()).ok_or(format!("cue {i}: '{k}' must be a number of seconds"));
        let (st, en) = (num("start")?, num("end")?);
        let text = q.get("text").and_then(|v| v.as_str()).map(|t| t.replace("\\n", "\n")).unwrap_or_default();
        if st < 0.0 { return Err(format!("cue {i}: start {st} is before 0")); }
        if en <= st { return Err(format!("cue {i}: end {en} must be after start {st}")); }
        if text.trim().is_empty() { return Err(format!("cue {i}: text is empty")); }
        if st < prev_end - 1e-6 { return Err(format!("cue {i}: starts at {st} s, before cue {} ends at {prev_end} s; cues must be in time order and not overlap", i - 1)); }
        let body: Vec<&str> = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
        srt.push_str(&format!("{}\n{} --> {}\n{}\n\n", i + 1, stamp(st), stamp(en), body.join("\n")));
        prev_end = en;
    }
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!("kimo_cues_{}_{}.srt", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::write(&path, &srt).map_err(|e| format!("could not stage the cues: {e}"))?;
    let mut args = a.clone(); if let Some(o) = args.as_object_mut() { o.remove("cues"); o.insert("source".into(), json!("srt")); o.insert("path".into(), json!(path.to_string_lossy())); }
    let r = add_captions_inner(ss, &args); let _ = std::fs::remove_file(&path); r
}
fn parse_time(v: &str) -> Result<f64, String> {
    let t = v.trim().replace(',', ".");
    let p: Vec<_> = t.split(':').collect();
    if p.len() != 3 {
        return Err("SRT timestamp needs HH:MM:SS,mmm".into());
    }
    let nums: Vec<f64> = p
        .iter()
        .map(|s| s.parse::<f64>().map_err(|_| "invalid timestamp".into()))
        .collect::<Result<_, String>>()?;
    if nums.iter().any(|v| !v.is_finite() || *v < 0.) || nums[1] >= 60. || nums[2] >= 60. {
        return Err("timestamp out of range".into());
    }
    Ok(nums[0] * 3600. + nums[1] * 60. + nums[2])
}
fn set_caption_style_inner(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "caption_id")?;
    let g = ss
        .project
        .editorial
        .captions
        .get(id)
        .ok_or("no caption group")?
        .clone();
    let name = str_arg(a, "style")?;
    let (w, h) = (ss.project.width as f64, ss.project.height as f64);
    for cid in g.clips {
        let c = ss
            .project
            .find_clip_mut(&cid)
            .ok_or("caption clip was deleted")?;
        style(c, name, a, w, h)?;
    }
    ss.project.editorial.captions.get_mut(id).unwrap().style = name.into();
    Ok(json!({"ok":true}))
}
fn edit_caption_inner(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let cid = str_arg(a, "clip_id")?;
    if !ss
        .project
        .editorial
        .captions
        .values()
        .any(|g| g.clips.iter().any(|x| x == cid))
    {
        return Err("not a caption cue".into());
    }
    let c = get(ss, a)?;
    if let Some(t) = a.get("text") {
        if let Source::Text { text, .. } = &mut c.source {
            *text = t.as_str().ok_or("text must be string")?.into();
        }
    }
    c.start = finite(a, "start", c.start, 0., 86400.)?;
    c.duration = finite(a, "duration", c.duration, 0.001, 86400.)?;
    Ok(json!({"clip_id":cid,"start":c.start,"duration":c.duration}))
}
fn burn_in_inner(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let g = ss
        .project
        .editorial
        .captions
        .get_mut(str_arg(a, "caption_id")?)
        .ok_or("no caption group")?;
    g.burn_in = a["enabled"].as_bool().ok_or("enabled boolean required")?;
    Ok(json!({"burn_in":g.burn_in}))
}
fn list_captions(ss: &mut Session, _: &Value) -> Result<Value, String> {
    Ok(json!(ss.project.editorial.captions))
}
/// Every add_audio_effect kind, in schema order.
const KINDS: &[&str] = &["eq", "compressor", "deesser", "reverb", "denoise", "noise_gate", "limiter", "dehum", "delay", "bandpass", "chorus", "flanger", "phaser", "declick", "tremolo", "biquad", "fir", "mix_matrix"];
/// FilmCraft's audio effects (crate kimo_fc_audio) as add_audio_effect kinds: the effect id, with `_dsp` added where kimo
/// already has an ffmpeg-based kind of that name. Parameter names are the effect's ids with dots as underscores.
pub fn dsp_kinds() -> Vec<(String, &'static kimo_fc_audio::EffectInfo)> {
    kimo_fc_audio::effects().iter().filter(|e| e.id != "loudness_meter").map(|e| (if KINDS[..15].contains(&e.id) { format!("{}_dsp", e.id) } else { e.id.to_string() }, e)).collect()
}
fn dsp_param_doc(s: &kimo_fc_audio::ParamSpec) -> String {
    use kimo_fc_audio::Unit as U;
    let unit = match s.unit { U::Decibels => " dB", U::Hertz => " Hz", U::Milliseconds => " ms", U::Seconds => " s", U::Percent => " %", U::Semitones => " semitones", U::Ratio => ":1", U::Bpm => " BPM", _ => "" };
    if !s.choices.is_empty() { format!("{}: {} (default {})", s.id.replace('.', "_"), s.choices.iter().enumerate().map(|(i, c)| format!("{i} {c}")).collect::<Vec<_>>().join(", "), s.default) }
    else if s.unit == U::Toggle { format!("{} 0/1 (default {})", s.id.replace('.', "_"), s.default) }
    else { format!("{} {}..{}{unit} (default {})", s.id.replace('.', "_"), s.min, s.max, s.default) }
}
/// A FilmCraft DSP effect from an add_audio_effect-style kind and params object (validated: names and ranges).
pub fn dsp_effect_from(kind: &str, p: &Value) -> Result<AudioEffect, String> {
    let (_, info) = dsp_kinds().into_iter().find(|(k, _)| k == kind).ok_or_else(|| format!("unknown audio effect '{kind}'; kinds: {}", dsp_kinds().iter().map(|k| k.0.as_str()).collect::<Vec<_>>().join(", ")))?;
    let map = p.as_object().ok_or("params must be an object")?; let mut params = std::collections::BTreeMap::new();
    for (k, v) in map {
        let Some(spec) = info.params.iter().find(|s| s.id.replace('.', "_") == *k) else { return Err(format!("unknown {kind} parameter {k}; {kind} takes: {}", info.params.iter().map(dsp_param_doc).collect::<Vec<_>>().join(", "))) };
        let x = v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{kind}.{k} must be a number"))?;
        if (x as f32) < spec.min - 1e-6 || (x as f32) > spec.max + 1e-6 { return Err(format!("{kind}.{k} must be {}..{}, got {x}", spec.min, spec.max)); }
        params.insert(spec.id.to_string(), x);
    }
    Ok(AudioEffect::Dsp { id: info.id.to_string(), params })
}
fn add_dsp_effect(ss: &mut Session, a: &Value, info: &'static kimo_fc_audio::EffectInfo, kind: &str) -> Result<Value, String> {
    let p = a.get("params").cloned().unwrap_or(json!({})); let map = p.as_object().ok_or("params must be an object")?;
    let mut params = std::collections::BTreeMap::new();
    for (k, v) in map {
        let Some(spec) = info.params.iter().find(|s| s.id.replace('.', "_") == *k) else { return Err(format!("unknown {kind} parameter {k}; {kind} takes: {}", info.params.iter().map(dsp_param_doc).collect::<Vec<_>>().join(", "))) };
        let x = v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{kind}.{k} must be a number"))?;
        if (x as f32) < spec.min - 1e-6 || (x as f32) > spec.max + 1e-6 { return Err(format!("{kind}.{k} must be {}..{}, got {x}", spec.min, spec.max)); }
        params.insert(spec.id.to_string(), x);
    }
    let c = get(ss, a)?; if !matches!(c.source, Source::Media { .. }) { return Err("audio effects require media clip".into()); }
    c.audio.effects.push(AudioEffect::Dsp { id: info.id.to_string(), params: params.clone() });
    Ok(json!({"kind": kind, "effect": info.name, "params": params, "index": c.audio.effects.len() - 1}))
}
fn add_audio_effect_inner(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let p = a.get("params").cloned().unwrap_or(json!({}));
    let kind = str_arg(a, "kind")?;
    if let Some((_, info)) = dsp_kinds().into_iter().find(|(k, _)| k == kind) { return add_dsp_effect(ss, a, info, kind); }
    if ["biquad","fir","mix_matrix"].contains(&kind){let e=crate::ext::audio_filters::parse_effect(kind,&p)?;let c=get(ss,a)?;if !matches!(c.source,Source::Media{..}){return Err("audio effects require media clip".into());}c.audio.effects.push(e);return Ok(json!({"effect_index":c.audio.effects.len()-1}));}
    let allowed: &[&str] = match kind {
        "eq" => &["frequency", "width", "gain_db"],
        "compressor" => &[
            "threshold_db",
            "ratio",
            "attack_ms",
            "release_ms",
            "makeup_db",
        ],
        "deesser" => &["intensity", "max", "frequency"],
        "reverb" => &["decay", "delay_ms"],
        "denoise" => &["reduction_db", "floor_db"],
        "noise_gate" => &["threshold_db", "range_db", "ratio", "attack_ms", "release_ms"],
        "limiter" => &["ceiling_db", "attack_ms", "release_ms"],
        "dehum" => &["frequency", "harmonics", "q"],
        "delay" => &["delay_ms", "feedback", "mix"],
        "bandpass" => &["frequency", "width"],
        "chorus" => &["delay_ms", "depth_ms", "rate_hz", "mix"],
        "flanger" => &["delay_ms", "depth_ms", "regen", "rate_hz"],
        "phaser" => &["rate_hz", "decay"],
        "declick" => &["threshold"],
        "tremolo" => &["rate_hz", "depth"],
        _ => return Err(format!("unknown audio effect '{kind}'; kinds: {}, {}", KINDS.join(", "), dsp_kinds().iter().map(|k| k.0.as_str()).collect::<Vec<_>>().join(", "))),
    };
    // valid names with their range and default, so a wrong name is fixed in one retry
    let spec = |k: &str| -> &str { match (kind, k) {
        ("eq", "frequency") => "20..20000 Hz, default 1000", ("eq", "width") => "Q 0.1..20, default 1", ("eq", "gain_db") => "-24..24, default 0",
        ("compressor", "threshold_db") => "-60..0, default -18", ("compressor", "ratio") => "1..20, default 3", ("compressor", "attack_ms") => "0.01..2000, default 10",
        ("compressor", "release_ms") => "0.01..9000, default 200", ("compressor", "makeup_db") => "0..36, default 0",
        ("deesser", _) => "0..1, default 0.5", ("reverb", "decay") => "default 0.3", ("reverb", "delay_ms") => "6..240, default 60",
        ("denoise", "reduction_db") => "default 12", ("denoise", "floor_db") => "default -50",
        ("noise_gate", "threshold_db") => "-80..0 dBFS, default -40 (signal below this is attenuated)", ("noise_gate", "range_db") => "-100..0 dBFS, default -60 (output level when fully closed)",
        ("noise_gate", "ratio") => "1..9000, default 4", ("noise_gate", "attack_ms") => "0.01..9000, default 20", ("noise_gate", "release_ms") => "0.01..9000, default 250",
        ("dehum", "frequency") => "50 or 60 Hz (the local mains frequency), default 50", ("dehum", "harmonics") => "1..8 notches (hum, 2x, 3x...), default 4", ("dehum", "q") => "5..100 (higher = narrower notch), default 30",
        ("delay", "delay_ms") => "20..2000, default 350", ("delay", "feedback") => "0..0.9 (each repeat this much quieter), default 0.4", ("delay", "mix") => "0..1, default 0.35",
        ("bandpass", "frequency") => "100..8000 Hz, default 1500 (telephone)", ("bandpass", "width") => "Q 0.2..10, default 0.7",
        ("chorus", "delay_ms") => "10..80, default 40", ("chorus", "depth_ms") => "0.5..10, default 2", ("chorus", "rate_hz") => "0.05..5, default 0.4", ("chorus", "mix") => "0..1, default 0.4",
        ("flanger", "delay_ms") => "0..30, default 2", ("flanger", "depth_ms") => "0..10, default 3", ("flanger", "regen") => "-95..95 %, default 30", ("flanger", "rate_hz") => "0.1..10, default 0.5",
        ("phaser", "rate_hz") => "0.1..2, default 0.5", ("phaser", "decay") => "0..0.99, default 0.4",
        ("declick", "threshold") => "1..100 (lower removes more), default 2",
        ("tremolo", "rate_hz") => "0.1..20, default 5", ("tremolo", "depth") => "0..1, default 0.5",
        ("limiter", "ceiling_db") => "-40..0 dBFS, default -1 (true ceiling; output never exceeds it)", ("limiter", "attack_ms") => "0.1..80, default 5", ("limiter", "release_ms") => "1..8000, default 50",
        _ => "" } };
    let map = p.as_object().ok_or_else(|| format!("params must be an object; {kind} takes: {}", allowed.iter().map(|k| format!("{k} ({})", spec(k))).collect::<Vec<_>>().join(", ")))?;
    for k in map.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(format!("unknown {kind} parameter {k}; {kind} takes: {}", allowed.iter().map(|k| format!("{k} ({})", spec(k))).collect::<Vec<_>>().join(", ")));
        }
    }
    let f = |k, d, lo, hi| finite(&p, k, d, lo, hi);
    let e = match kind {
        "eq" => AudioEffect::Eq {
            frequency: f("frequency", 1000., 20., 20000.)?,
            width: f("width", 1., 0.1, 20.)?,
            gain_db: f("gain_db", 0., -24., 24.)?,
        },
        "compressor" => AudioEffect::Compressor {
            threshold_db: f("threshold_db", -18., -60., 0.)?,
            ratio: f("ratio", 3., 1., 20.)?,
            attack_ms: f("attack_ms", 10., 0.01, 2000.)?,
            release_ms: f("release_ms", 200., 0.01, 9000.)?,
            makeup_db: f("makeup_db", 0., 0., 36.)?,
        },
        "deesser" => AudioEffect::Deesser {
            intensity: f("intensity", 0.5, 0., 1.)?,
            max: f("max", 0.5, 0., 1.)?,
            frequency: f("frequency", 0.5, 0., 1.)?,
        },
        "reverb" => AudioEffect::Reverb {
            decay: f("decay", 0.3, 0., 0.8)?,
            delay_ms: f("delay_ms", 60., 6., 240.)?,
        },
        "noise_gate" => AudioEffect::NoiseGate {
            threshold_db: f("threshold_db", -40., -80., 0.)?,
            range_db: f("range_db", -60., -100., 0.)?,
            ratio: f("ratio", 4., 1., 9000.)?,
            attack_ms: f("attack_ms", 20., 0.01, 9000.)?,
            release_ms: f("release_ms", 250., 0.01, 9000.)?,
        },
        "limiter" => AudioEffect::Limiter {
            ceiling_db: f("ceiling_db", -1., -40., 0.)?,
            attack_ms: f("attack_ms", 5., 0.1, 80.)?,
            release_ms: f("release_ms", 50., 1., 8000.)?,
        },
        "dehum" => { let fq = f("frequency", 50., 40., 70.)?; AudioEffect::Dehum { frequency: if fq < 55. { 50. } else { 60. }, harmonics: f("harmonics", 4., 1., 8.)?.round(), q: f("q", 30., 5., 100.)? } }
        "delay" => AudioEffect::Delay { delay_ms: f("delay_ms", 350., 20., 2000.)?, feedback: f("feedback", 0.4, 0., 0.9)?, mix: f("mix", 0.35, 0., 1.)? },
        "bandpass" => AudioEffect::Bandpass { frequency: f("frequency", 1500., 100., 8000.)?, width: f("width", 0.7, 0.2, 10.)? },
        "chorus" => AudioEffect::Chorus { delay_ms: f("delay_ms", 40., 10., 80.)?, depth_ms: f("depth_ms", 2., 0.5, 10.)?, rate_hz: f("rate_hz", 0.4, 0.05, 5.)?, mix: f("mix", 0.4, 0., 1.)? },
        "flanger" => AudioEffect::Flanger { delay_ms: f("delay_ms", 2., 0., 30.)?, depth_ms: f("depth_ms", 3., 0., 10.)?, regen: f("regen", 30., -95., 95.)?, rate_hz: f("rate_hz", 0.5, 0.1, 10.)? },
        "phaser" => AudioEffect::Phaser { rate_hz: f("rate_hz", 0.5, 0.1, 2.)?, decay: f("decay", 0.4, 0., 0.99)? },
        "declick" => AudioEffect::Declick { threshold: f("threshold", 2., 1., 100.)? },
        "tremolo" => AudioEffect::Tremolo { rate_hz: f("rate_hz", 5., 0.1, 20.)?, depth: f("depth", 0.5, 0., 1.)? },
        _ => AudioEffect::Denoise {
            reduction_db: f("reduction_db", 12., 0.01, 97.)?,
            floor_db: f("floor_db", -50., -80., -20.)?,
        },
    };
    let c = get(ss, a)?;
    if !matches!(c.source, Source::Media { .. }) {
        return Err("audio effects require media clip".into());
    }
    c.audio.effects.push(e);
    Ok(json!({"effect_index":c.audio.effects.len()-1}))
}
fn remove_audio_effect_inner(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let i = a["effect_index"]
        .as_u64()
        .ok_or("effect_index integer required")? as usize;
    let c = get(ss, a)?;
    if i >= c.audio.effects.len() {
        return Err("no audio effect index".into());
    }
    c.audio.effects.remove(i);
    Ok(json!({"ok":true}))
}
fn set_audio_pan_inner(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let pan = finite(a, "pan", 0., -1., 1.)?;
    get(ss, a)?.audio.pan.base = pan;
    Ok(json!({"pan":pan,"law":"stereo balance; attenuate opposite channel"}))
}
fn clip_pcm(ss: &Session, id: &str) -> Result<Vec<f32>, String> {
    let c = ss.project.find_clip(id).ok_or("no clip")?;
    let Source::Media { asset } = &c.source else {
        return Err("media clip required".into());
    };
    crate::media_pins::verify_asset(&ss.project, asset)?;
    let path = &ss.project.resolve(&ss.project.assets.get(asset).ok_or("no asset")?.path);
    if crate::ext::aaf_tools::verified_external_edit::is_audio_member(&ss.project,asset){
        crate::ext::aaf_tools::verified_external_edit::decode_reviewed_audio(&ss.project,asset,c)
    }else if crate::ext::verified_op1a_source::is_audio_member(&ss.project,asset){
        crate::ext::verified_op1a_source::decode_reviewed_audio(&ss.project,asset,c)
    }else{crate::audio::strict_decode_asset(&ss.project,path,c)}.map_err(|e|e.to_string())
}
fn measure_loudness(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let pcm = if let Some(id) = a["clip_id"].as_str() {
        clip_pcm(ss, id)?
    } else {
        crate::audio::mix_strict(&ss.project).map_err(|e| e.to_string())?
    };
    let tp = match a.get("true_peak") {
        Some(v) => v.as_bool().ok_or("true_peak boolean required")?,
        None => false,
    };
    let extra = loudness_extras(a)?;
    let true_peak = if tp {
        crate::editorial::true_peak_4x(&pcm)?
    } else {
        None
    };
    let l = loudness(&pcm);
    let peak = pcm.iter().map(|v| v.abs() as f64).fold(0., f64::max);
    let mut out = json!({"integrated_lufs":l,"sample_peak_dbfs":if peak>0.{Some(20.*peak.log10())}else{None},"method":"EBU R128 stereo 48k; clip measurement post filters, before volume/pan; timeline post mix/limiter","minimum_seconds":0.4,"true_peak_dbfs":true_peak,"true_peak_method":if tp{Some("4x 64-tap Blackman-windowed sinc estimate, not certified")}else{None}});
    // v6 optional outputs: present only when their argument is given, so a v5 call returns v5 bytes
    if let Some(x) = extra { x.apply(&pcm, &mut out)?; }
    Ok(out)
}
/// The v6 optional arguments of measure_loudness; None when none is given (v5 output).
struct LoudnessExtras { curve: Option<(bool, bool)>, hop: usize, max_points: Option<usize>, lra: Option<usize>, clip_db: Option<f64> }
/// A hop in seconds as a count of 10 ms chunks: 0.1..3.0 s, a multiple of 0.01 s.
fn hop_chunks(a: &Value, k: &str) -> Result<usize, String> {
    let v = match a.get(k) { None => 0.1, Some(v) => v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{k} must be a number of seconds"))? };
    let c = (v * 100.).round();
    if !(10.0..=300.0).contains(&c) || (c / 100. - v).abs() > 1e-9 { return Err(format!("{k} must be 0.1..3 s in 0.01 s steps")); }
    Ok(c as usize)
}
fn loudness_extras(a: &Value) -> Result<Option<LoudnessExtras>, String> {
    let curve = match a.get("curve") {
        None => None,
        Some(v) => Some(match v.as_str() { Some("momentary") => (true, false), Some("short_term") => (false, true), Some("both") => (true, true), _ => return Err("curve must be momentary, short_term or both".into()) }),
    };
    let lra = match a.get("lra") { None => false, Some(v) => v.as_bool().ok_or("lra boolean required")? };
    let clip_db = match a.get("clip_threshold_dbfs") { None => None, Some(v) => Some(v.as_f64().filter(|x| x.is_finite() && (-60.0..=0.0).contains(x)).ok_or("clip_threshold_dbfs must be a number -60..0")?) };
    if (a.get("hop_s").is_some() || a.get("max_points").is_some()) && curve.is_none() { return Err("hop_s / max_points need curve".into()); }
    if a.get("lra_hop_s").is_some() && !lra { return Err("lra_hop_s needs lra=true".into()); }
    if curve.is_none() && !lra && clip_db.is_none() { return Ok(None); }
    let hop = hop_chunks(a, "hop_s")?;
    let max_points = match a.get("max_points") { None => None, Some(v) => Some(v.as_u64().filter(|n| (10..=100_000).contains(n)).ok_or("max_points must be an integer 10..100000")? as usize) };
    let lra = if lra { Some(hop_chunks(a, "lra_hop_s")?) } else { None };
    Ok(Some(LoudnessExtras { curve, hop, max_points, lra, clip_db }))
}
impl LoudnessExtras {
    fn apply(&self, pcm: &[f32], out: &mut Value) -> Result<(), String> {
        let chunks = if self.curve.is_some() || self.lra.is_some() { crate::editorial::k_energy(pcm).map(|e| crate::editorial::k_energy_chunks(&e)).unwrap_or_default() } else { vec![] };
        let max = |v: &[Option<f64>]| v.iter().flatten().copied().fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.max(x))));
        if let Some((mo, st)) = self.curve {
            // max_points raises the hop (in 10 ms steps) so the longer series (momentary) holds at most max_points readings
            let span = chunks.len().saturating_sub(40);
            let hop = match self.max_points { Some(m) => self.hop.max(span.div_ceil(m - 1)), None => self.hop };
            if span / hop + 1 > 100_000 { return Err(format!("curve would hold {} readings (cap 100000); raise hop_s or pass max_points", span / hop + 1)); }
            let series = |win: usize| { let v = crate::editorial::loudness_series(&chunks, win, hop); json!({"window_s": win as f64 / 100., "hop_s": hop as f64 / 100., "first_end_s": win as f64 / 100., "max_lufs": max(&v), "lufs": v}) };
            let mut c = json!({"requested_hop_s": self.hop as f64 / 100., "max_points": self.max_points, "t": "reading k covers [first_end_s - window_s + k*hop_s, first_end_s + k*hop_s) seconds from the start of the measured audio (clip start for clip_id, timeline 0 for the mix)", "gating": "none (EBU Tech 3341 momentary / short-term are ungated)", "k_weighting": "BS.1770 two-stage 48 kHz filter, the one integrated_lufs uses; a trailing part under 10 ms is not read", "null": "window energy exactly 0"});
            if mo { c["momentary"] = series(40); }
            if st { c["short_term"] = series(300); }
            out["loudness_curve"] = c;
        }
        if let Some(h) = self.lra {
            let st = crate::editorial::loudness_series(&chunks, 300, h);
            let r = crate::editorial::loudness_range(&st);
            out["loudness_range"] = json!({"lra_lu": r.map(|r| r.0), "low_lufs": r.map(|r| r.1), "high_lufs": r.map(|r| r.2), "readings_used": r.map_or(0, |r| r.3), "readings_total": st.len(), "short_term_hop_s": h as f64 / 100.,
                "method": "EBU Tech 3342: short-term (3 s) readings every short_term_hop_s, absolute gate -70 LUFS, relative gate -20 LU below the energy mean of the absolutely gated readings, LRA = 95th - 10th percentile (nearest rank, index round(p*(n-1))); null under 3 s or when nothing passes the gates"});
        }
        if let Some(db) = self.clip_db {
            let (samples, frames) = crate::editorial::count_clipped(pcm, 10f64.powf(db / 20.));
            out["clipping"] = json!({"threshold_dbfs": db, "clipped_samples": samples, "clipped_frames": frames, "samples_total": pcm.len(), "counted": "clipped_samples: channel samples with |x| >= 10^(threshold_dbfs/20); clipped_frames: stereo frames where either channel is; decoded 16-bit sources top out at 32767/32768 (-0.00027 dBFS), so a 0 threshold misses full-scale 16-bit samples"});
        }
        Ok(())
    }
}
fn normalize_loudness_inner(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "clip_id")?;
    let target = finite(a, "target_lufs", -14., -36., -5.)?;
    let pcm = clip_pcm(ss, id)?;
    let before = loudness(&pcm).ok_or("silent or shorter than 400ms; cannot normalize")?;
    let delta = target - before;
    if delta.abs() > 40. {
        return Err("normalization requires over 40dB gain; refused".into());
    }
    let gain = 10f64.powf(delta / 20.);
    let peak = pcm.iter().map(|v| v.abs() as f64).fold(0., f64::max) * gain;
    if peak > 10f64.powf(-1. / 20.) {
        // name the numbers: how far the peaks go over, and the loudest target that still fits under -1 dBFS
        let peak_db = 20. * (peak / gain).log10();
        let fits = before + (-1. - peak_db);
        return Err(format!("target {target:.1} LUFS needs {delta:+.1} dB, which takes the clip's sample peak from {peak_db:.1} dBFS to {:.1} dBFS, over the -1 dBFS headroom. The loudest target that fits is {:.1} LUFS (clip now {before:.1} LUFS). For a louder clip, tame the peaks first with add_audio_effect {{clip_id, kind: \"compressor\", params: {{threshold_db: -24, ratio: 4}}}} (normalize measures the clip after its effects; a compressor with a short attack_ms catches fast peaks), then normalize again.", peak_db + delta, (fits * 10.).floor() / 10.));
    }
    let c = get(ss, a)?;
    c.audio.volume = Prop::new(gain);
    Ok(
        json!({"measured_lufs":before,"target_lufs":target,"gain_db":delta,"volume_replaced":true,"note":"final mix may differ; remeasure timeline"}),
    )
}
fn auto_duck_inner(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let track = str_arg(a, "track")?;
    let speech = match a.get("detect") {
        None => false,
        Some(v) => match v.as_str() { Some("rms") => false, Some("speech") => true, _ => return Err("detect must be \"rms\" or \"speech\"".into()) },
    };
    let hold = finite(a, "hold", 0., 0., 5.)?;
    if speech && a.get("speech_windows").is_some() {
        return Err("detect \"speech\" cannot be combined with speech_windows".into());
    }
    let under = if a.get("speech_windows").is_some() { "" } else { str_arg(a, "under")? };
    if track == under {
        return Err("tracks must differ".into());
    }
    let amount = finite(a, "amount_db", -12., -60., 0.)?;
    let threshold = if a.get("speech_windows").is_some() || speech {-35.0}else{finite(a, "threshold_db", -35., -70., 0.)?};
    let attack = finite(a, "attack", 0.1, 0.01, 2.)?;
    let release = finite(a, "release", 0.3, 0.01, 5.)?;
    // V10: "smooth" eases every ramp in and out (an S curve, no corner where the duck starts or lands); default linear
    let smooth = match a.get("curve").and_then(|v| v.as_str()) { None | Some("linear") => false, Some("smooth") => true, Some(o) => return Err(format!("curve must be \"linear\" or \"smooth\", not '{o}'")) };
    if let Some(w) = a.get("speech_windows") {
        let arr = w.as_array().filter(|v| v.len() <= 1000).ok_or("speech_windows must hold 0..1000 [start,end] pairs")?;
        let mut windows = vec![];
        for (i,v) in arr.iter().enumerate() {
            let pair = v.as_array().filter(|v| v.len()==2).ok_or_else(||format!("speech_windows[{i}] must be [start,end]"))?;
            let x = pair[0].as_f64().ok_or_else(||format!("speech_windows[{i}].start must be numeric"))?;
            let y = pair[1].as_f64().ok_or_else(||format!("speech_windows[{i}].end must be numeric"))?;
            if !x.is_finite() || !y.is_finite() || x < 0.0 || y <= x { return Err(format!("speech_windows[{i}] needs finite 0 <= start < end")); }
            windows.push((x,y+hold));
        }
        let mut r = duck_windows(ss, track, windows, amount, attack, release, a.get("under").is_some(), smooth)?;
        if a.get("hold").is_some() { r["hold"] = json!(hold); }
        return Ok(r);
    }
    let mut p = ss.project.clone();
    p.tracks.retain(|t| t.id == under);
    if p.tracks.is_empty() {
        return Err("no under track".into());
    }
    let pcm = crate::audio::mix_strict(&p).map_err(|e| e.to_string())?;
    if speech {
        let vad = crate::perception::vad::analyze(&pcm, &crate::perception::vad::Params::default()).map_err(|e| format!("speech detection: {e}"))?;
        let windows = vad.speech.iter().filter(|w| w.end > w.start).map(|w| (w.start, w.end + hold)).collect();
        let mut r = duck_windows(ss, track, windows, amount, attack, release, false, smooth)?;
        r["mode"] = json!("speech"); r["detector"] = json!("vad"); r["hold"] = json!(hold);
        return Ok(r);
    }
    let hop = 2400usize;
    let mut env = vec![];
    for b in pcm.chunks(hop * 2) {
        let rms = (b.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / b.len() as f64).sqrt();
        env.push(if rms > 10f64.powf(threshold / 20.) {
            10f64.powf(amount / 20.)
        } else {
            1.
        });
    }
    // hold (a compressor's hold): the duck stays down for hold seconds after the last ducked hop, then releases
    let hold_hops = (hold / 0.05).round() as usize;
    if hold_hops > 0 {
        let mut since: Option<(usize, f64)> = None; // (hops since the last ducked hop, its target)
        for v in env.iter_mut() {
            if *v < 1. { since = Some((0, *v)); }
            else if let Some((k, g)) = since { if k < hold_hops { *v = g; since = Some((k + 1, g)); } else { since = None; } }
        }
    }
    let tr = ss
        .project
        .tracks
        .iter_mut()
        .find(|t| t.id == track && !t.locked)
        .ok_or("missing/locked target track")?;
    for ca in tr.clips.iter_mut() {
        let c = &**ca;
        let mut gain = 1.;
        let mut prop = Prop::new(1.);
        for (i, target) in env.iter().enumerate() {
            let t = i as f64 * 0.05 - c.start;
            if t < 0. {
                continue;
            }
            if t > c.duration {
                break;
            }
            let tau = if *target < gain { attack } else { release };
            gain = *target + (gain - *target) * (-0.05 / tau).exp();
            prop.set_key(t, gain, Ease::Linear);
        }
        if prop.keys.iter().all(|k| (k.v - 1.0).abs() < 1e-12) { prop = Prop::new(1.0); } // unity everywhere: keep the default (keyless) envelope
        // write only when the envelope really changes, so clips outside the dialogue stay shared with the undo snapshot
        if serde_json::to_value(&ca.audio.duck_gain).ok() != serde_json::to_value(&prop).ok() { std::sync::Arc::make_mut(ca).audio.duck_gain = prop; }
    }
    let mut r = json!({"clips":tr.clips.len(),"envelope_step":0.05,"separate_from_volume":true});
    if a.get("detect").is_some() || a.get("hold").is_some() { r["mode"] = json!("rms"); r["hold"] = json!(hold); }
    Ok(r)
}
/// Explicit or detected speech windows (ends already extended by hold) -> exact relative duck gain inside the windows,
/// linear attack pre-roll / release post-roll; windows sorted/merged, then clamped to the target clip extents.
fn duck_windows(ss: &mut Session, track: &str, mut windows: Vec<(f64, f64)>, amount: f64, attack: f64, release: f64, under_ignored: bool, smooth: bool) -> Result<Value, String> {
        windows.sort_by(|a,b|a.0.total_cmp(&b.0));
        let supplied=windows.len();let mut merged:Vec<(f64,f64)>=vec![];
        for (x,y) in windows {match merged.last_mut(){Some(l) if x<=l.1=>l.1=l.1.max(y),_=>merged.push((x,y))}}
        let merged_count=supplied-merged.len();
        let rt=ss.project.tracks.iter().find(|t|t.id==track).ok_or("missing target track")?;
        let mut spans:Vec<(f64,f64)>=rt.clips.iter().map(|c|(c.start,c.start+c.duration)).filter(|(x,y)|x<y).collect();spans.sort_by(|a,b|a.0.total_cmp(&b.0));
        let mut extents:Vec<(f64,f64)>=vec![];for (x,y) in spans{match extents.last_mut(){Some(l)if x<=l.1=>l.1=l.1.max(y),_=>extents.push((x,y))}}
        let mut windows_clamped=0usize;let mut windows=vec![];
        for (x,y) in merged {let mut unchanged=false;for &(lo,hi) in &extents{let (a,b)=(x.max(lo),y.min(hi));if a<b {windows.push((a,b));if a==x&&b==y{unchanged=true;}}}if !unchanged{windows_clamped+=1;}}
        let mut keyframes_created=0usize;
        let tr = ss.project.tracks.iter_mut().find(|t|t.id==track && !t.locked).ok_or("missing/locked target track")?;
        let gain=10f64.powf(amount/20.0);
        for clip in tr.clips.iter_mut() {
            let c=&**clip;let mut times=vec![0.0,c.duration];
            for &(x,y) in &windows { for time in [x-attack,x,y,y+release] { let local=time-c.start;if local>0.0 && local<c.duration {times.push(local);} } }
            times.sort_by(f64::total_cmp);times.dedup();
            let mut prop=Prop::new(1.0);
            for local in times { let t=c.start+local;let v=windows.iter().map(|&(x,y)| {
                if t<x-attack || t>y+release {1.0} else if t<x {1.0+(gain-1.0)*(t-(x-attack))/attack} else if t<=y {gain} else {gain+(1.0-gain)*(t-y)/release}
            }).fold(1.0,f64::min);prop.set_key(local,v,if smooth {Ease::InOut} else {Ease::Linear}); }
            if prop.keys.iter().all(|k|(k.v-1.0).abs()<1e-12) {prop=Prop::new(1.0);}
            keyframes_created+=prop.keys.len();
            if serde_json::to_value(&c.audio.duck_gain).ok()!=serde_json::to_value(&prop).ok(){std::sync::Arc::make_mut(clip).audio.duck_gain=prop;}
        }
        return Ok(json!({"clips":tr.clips.len(),"speech_windows":windows.len(),"windows_used":windows.iter().map(|(x,y)|json!([x,y])).collect::<Vec<_>>(),"merged_count":merged_count,"windows_clamped":windows_clamped,"under_ignored":under_ignored,"threshold_ignored":true,"envelope_cleared":windows.is_empty(),"keyframes_created":keyframes_created,"amount_db":amount,"separate_from_volume":true,"mode":"explicit_windows","attack":"linear pre-roll","release":"linear post-roll"}))
}
fn source_path(p:&Project,c:&Clip)->Result<String,String>{
    let Source::Media{asset}=&c.source else{return Err("sync requires media".into())};
    Ok(p.resolve(&p.assets.get(asset).ok_or("missing sync asset")?.path))
}

fn standalone_dailies(p:&Project,names:&[String])->Result<Vec<Clip>,String>{
    let mut out=vec![];
    for id in names {
        let (track,c)=p.tracks.iter().find_map(|t|t.clips.iter().find(|c|&c.id==id).map(|c|(t,c)))
            .ok_or("dailies requires top-level media clips")?;
        if track.locked || p.editorial.multicams.values().any(|m|m.track_id==track.id) {
            return Err("dailies clip is locked or managed by another multicam".into());
        }
        if !matches!(c.source,Source::Media{..}) || c.speed!=1. || c.retimed()
            || !matches!(c.time_mode,TimeMode::Normal) || c.posterize_fps>0.
            || !c.start.is_finite() || c.start<0. || !c.in_point.is_finite() || c.in_point<0.
            || !c.duration.is_finite() || c.duration<=0. {
            return Err("dailies requires finite normal 1x media without posterize".into());
        }
        if c.transition_in.is_some() || c.audio.lead!=0. || c.audio.tail!=0. {
            return Err("dailies requires unlinked takes without transitions or split-edit extensions".into());
        }
        out.push((**c).clone());
    }
    Ok(out)
}

fn sync_clips_inner(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let names=ids(a,"clip_ids")?;
    if !(2..=16).contains(&names.len()){return Err("sync requires 2..16 clips".into());}
    let clips=standalone_dailies(&ss.project,&names)?;
    let by=str_arg(a,"by")?;
    check_unbound(&ss.project,&names)?;
    let source_stamps=if by=="audio"||by=="recorded_timecode" {
        clips.iter().map(|c|{let path=source_path(&ss.project,c)?;
            let stamp=crate::proxy::stamp(std::path::Path::new(&path))?;Ok((path,stamp))
        }).collect::<Result<Vec<_>,String>>()?
    } else {vec![]};
    let mut offsets=vec![0.];let mut scores=vec![1.];
    let mut evidence=vec![];
    if by=="audio" {
        let window=finite(a,"window",30.,1.,60.)?;
        let lag=(finite(a,"max_offset",5.,0.05,10.)?*crate::audio::SR as f64).round()as i64;
        let threshold=finite(a,"min_correlation",0.75,0.1,1.)?;
        let channels=if let Some(v)=a.get("channels"){
            let v=v.as_array().filter(|v|v.len()==clips.len()).ok_or("channels needs one null (auto), 0=L or 1=R per clip")?;
            v.iter().map(|q|if q.is_null(){Ok(None)}else{q.as_u64().filter(|n|*n<=1).map(|q|Some(q as usize)).ok_or("invalid PCM channel index")}).collect::<Result<Vec<_>,_>>()?
        }else{vec![None;clips.len()]};
        let (base,bc)=dailies::read_pcm(&source_path(&ss.project,&clips[0])?,clips[0].in_point,clips[0].duration.min(window),channels[0])?;
        evidence.push(json!({"clip_id":names[0],"channel":bc,"reference":true,"measured_samples":base.len()}));
        for (idx,c) in clips.iter().enumerate().skip(1){
            let (pcm,ch)=dailies::read_pcm(&source_path(&ss.project,c)?,c.in_point,c.duration.min(window),channels[idx])?;
            let m=dailies::correlate(&base,&pcm,lag,threshold)
                .map_err(|e|format!("sync '{}' against '{}': {e}",c.id,clips[0].id))?;
            offsets.push(m.offset as f64/crate::audio::SR as f64);scores.push(m.score);
            evidence.push(json!({"clip_id":c.id,"channel":ch,"offset_samples":m.offset,
                "peak":m.score,"competing_peak":m.second,"overlap_samples":m.overlap,
                "polarity":m.polarity,"local_offsets_samples":m.anchors}));
        }
    }else if by=="timecode" || by=="recorded_timecode"{
        let mut starts=vec![];
        if by=="recorded_timecode"{
            if ["timecodes","fps","drop_frame","timecode_rates"].iter().any(|k|a.get(k).is_some()){
                return Err("recorded_timecode reads the source's rate and label; omit explicit timecode parameters".into());
            }
            for c in &clips{
                let tc=dailies::recorded_clock(&source_path(&ss.project,c)?)?;
                let time=dailies::seconds(&tc.label,tc.fps,tc.drop)?+c.in_point;
                starts.push(time);
                evidence.push(json!({"clip_id":c.id,"label":tc.label,"rate":tc.fps,"drop_frame":tc.drop,"basis":"recorded asset start plus in_point","source_in_point":c.in_point}));
            }
        }else{
            let labels=a["timecodes"].as_array().filter(|v|v.len()==clips.len()).ok_or("one source in-point SMPTE timecode per clip required")?;
            let fps=finite(a,"fps",ss.project.fps,1.,120.)?;
            let rates=if let Some(v)=a.get("timecode_rates"){
                v.as_array().filter(|q|q.len()==clips.len()).ok_or("one rate per timecode required")?
                    .iter().map(|v|v.as_f64().filter(|x|x.is_finite()&&*x>=1.&&*x<=120.).ok_or("invalid timecode rate")).collect::<Result<Vec<_>,_>>()?
            }else{vec![fps;clips.len()]};
            let drop=a.get("drop_frame").map(|v|v.as_bool().ok_or("drop_frame boolean required")).transpose()?;
            for (i,label) in labels.iter().enumerate(){
                let label=label.as_str().ok_or("timecode string required")?;
                let drop=drop.unwrap_or(label.contains(';'));
                starts.push(dailies::seconds(label,rates[i],drop)?);
                evidence.push(json!({"clip_id":names[i],"label":label,"rate":rates[i],"drop_frame":drop,"basis":"explicit source in-point"}));
            }
        }
        if starts.iter().copied().fold(f64::NEG_INFINITY,f64::max)-starts.iter().copied().fold(f64::INFINITY,f64::min)>12.*3600.{
            return Err("timecodes span >12 hours: ambiguous day rollover; supply explicit relative in-point labels".into());
        }
        for t in starts.iter().skip(1){offsets.push(t-starts[0]);scores.push(1.);}
    }else{return Err("by must be audio, timecode or recorded_timecode".into());}
    for (path,before) in source_stamps {
        if crate::proxy::stamp(std::path::Path::new(&path))?!=before {
            return Err("source changed during dailies analysis; no sync applied".into());
        }
    }
    let min=offsets.iter().copied().fold(0.,f64::min);
    let origin=clips[0].start;let sr=crate::audio::SR as f64;
    let anchor=(origin*sr).round();
    let starts:Vec<f64>=offsets.iter().map(|off|(anchor+((off-min)*sr).round())/sr).collect();
    if starts.iter().zip(&clips).any(|(t,c)|!t.is_finite()||*t<0.||t+c.duration>crate::guard::limits().max_duration_s){
        return Err("sync would exceed timeline duration limits".into());
    }
    let dry=a.get("dry_run").map(|v|v.as_bool().ok_or("dry_run boolean required")).transpose()?.unwrap_or(false);
    let positions:Vec<_>=starts.iter().zip(&clips).map(|(t,c)|{
        let picture=(t*ss.project.fps).round() as i64;
        json!({"clip_id":c.id,"start_seconds":t,"start_samples":(t*sr).round()as i64,
            "nearest_picture_frame":picture,"picture_grid_residual_seconds":t-picture as f64/ss.project.fps,
            "source_in_samples":(c.in_point*sr).round()as i64,"source_in_residual_seconds":c.in_point-(c.in_point*sr).round()/sr})
    }).collect();
    if !dry{for (id,start) in names.iter().zip(starts){ss.project.find_clip_mut(id).unwrap().start=start;}}
    Ok(json!({"clip_ids":names,"offsets_seconds":offsets,"correlations":scores,"origin_shift":-min,"method":by,
        "audio_resolution_seconds":1./sr,"audio_sample_rate":crate::audio::SR,"dry_run":dry,"no_history":dry,"positions":positions,
        "evidence":evidence,"timecode_mode":"explicit source in-point or embedded source-start SMPTE; per-source rates; no midnight wrap",
        "clock_model":"constant offset; does not correct drift or infer acoustic propagation delay"}))
}

fn inspect_ltc(ss:&mut Session,a:&Value)->Result<Value,String>{
    let id=str_arg(a,"asset_id")?;let channel=a.get("channel").and_then(Value::as_u64).filter(|v|*v<=7).ok_or("explicit native LTC channel 0..7 required")? as usize;
    let first=a.get("start_sample").map(|v|v.as_i64().filter(|n|*n>=0).ok_or("start_sample must be nonnegative integer")).transpose()?.unwrap_or(0);
    let count=a.get("sample_count").map(|v|v.as_i64().filter(|n|(24_000..=ltc::MAX_WINDOW).contains(n)).ok_or("sample_count must be 24000..2880000 native samples")).transpose()?.unwrap_or(480_000);
    let rate=ltc::parse_rate(a,"fps_num","fps_den","drop_frame")?;let words=a.get("return_words").map(|v|v.as_bool().ok_or("return_words must be boolean")).transpose()?.unwrap_or(false);
    Ok(ltc::measure(&ss.project,id,first,count,channel,rate)?.summary(words))
}
fn sync_ltc_clips(ss:&mut Session,a:&Value)->Result<Value,String>{
    let names=ids(a,"clip_ids")?;if !(2..=16).contains(&names.len()){return Err("LTC sync needs 2..16 independent media clips".into())}let clips=standalone_dailies(&ss.project,&names)?;check_unbound(&ss.project,&names)?;
    if names.iter().any(|id|crate::av_link::is_member(&ss.project,id)){return Err("LTC sync requires independent dailies; unlink existing linked A/V edit members first".into())}
    let rate=ltc::parse_rate(a,"fps_num","fps_den","drop_frame")?;
    let channels=a.get("channels").and_then(Value::as_array).filter(|v|v.len()==clips.len()).ok_or("one explicit native LTC channel per clip required")?.iter().map(|v|v.as_u64().filter(|v|*v<=7).map(|v|v as usize).ok_or("invalid explicit native LTC channel index 0..7")).collect::<Result<Vec<_>,_>>()?;
    let delays=a.get("signal_delay_samples").and_then(Value::as_array).filter(|v|v.len()==clips.len()).ok_or("one explicit calibrated signal_delay_samples integer per clip required (0 means assume no relative delay)")?.iter().map(|v|v.as_i64().filter(|v|(-48_000..=48_000).contains(v)).ok_or("signal_delay_samples must be signed integer -48000..48000")).collect::<Result<Vec<_>,_>>()?;
    let window=a.get("analysis_samples").map(|v|v.as_i64().filter(|n|(24_000..=ltc::MAX_WINDOW).contains(n)).ok_or("analysis_samples must be 24000..2880000 native samples")).transpose()?.unwrap_or(480_000);
    let dry=a.get("dry_run").map(|v|v.as_bool().ok_or("dry_run must be boolean")).transpose()?.unwrap_or(false);
    let sr=crate::audio::SR as f64;let anchor=a.get("anchor_sample").map(|v|v.as_i64().filter(|x|*x>=0).ok_or("anchor_sample must be nonnegative integer")).transpose()?.unwrap_or((clips[0].start*sr).round()as i64);
    if anchor as f64/sr>crate::guard::limits().max_duration_s{return Err("LTC anchor outside timeline duration limit".into())}
    let mut coords=vec![];let mut evidence=vec![];let mut assets=vec![];
    for (i,c) in clips.iter().enumerate(){crate::guard::check();let Source::Media{asset}=&c.source else{return Err("LTC clip missing original media".into())};let first=ltc::exact_sample(c.in_point)?;let q=c.duration*sr;let rounded=q.round();let extent=if (q-rounded).abs()<=8.*f64::EPSILON*q.abs().max(1.){rounded}else{q.floor()};let count=window.min(extent as i64);
        let measured=ltc::measure(&ss.project,asset,first,count,channels[i],rate).map_err(|e|format!("LTC clip '{}': {e}",c.id))?;let coord=measured.lock.clock_at(first,delays[i]).map_err(|e|format!("LTC clip '{}': {e}",c.id))?;coords.push(coord);assets.push(asset.clone());let mut row=measured.summary(false);row["clip_id"]=json!(c.id);row["source_in_samples"]=json!(first);row["signal_delay_samples"]=json!(delays[i]);row["source_in_ltc_clock_numerator"]=json!(i64::try_from(coord).map_err(|_|"LTC absolute source clock overflow")?);row["source_in_ltc_clock_denominator"]=json!(rate.num);evidence.push(row);
    }
    let min=*coords.iter().min().unwrap();let max=*coords.iter().max().unwrap();if max-min>12i128*3600*crate::audio::SR as i128*rate.num as i128{return Err("LTC labels span >12 hours: ambiguous day/jam sync; no placement applied".into())}
    let mut starts=Vec::with_capacity(clips.len());let mut positions=Vec::with_capacity(clips.len());
    for (i,&coord) in coords.iter().enumerate(){let(offset,residual)=ltc::rounded_offset(coord-min,rate.num)?;let sample=anchor.checked_add(offset).ok_or("LTC placement sample overflow")?;let start=sample as f64/sr;if !start.is_finite()||start<0.||start+clips[i].duration>crate::guard::limits().max_duration_s{return Err("LTC proposed clip start exceeds timeline duration limits".into())}let picture=(start*ss.project.fps).round()as i64;positions.push(json!({"clip_id":clips[i].id,"start_samples":sample,"start_seconds":start,"nearest_picture_frame":picture,"picture_grid_residual_seconds":start-picture as f64/ss.project.fps,"calibrated_relative_offset_samples":offset,"placement_rounding_residual_numerator":residual,"placement_rounding_residual_denominator":rate.num,"source_in_samples":evidence[i]["source_in_samples"]}));starts.push(start);}
    // Keep unrelated material intact; sync is a placement plan for isolated
    // dailies, not permission to overlap/cover another existing clip.
    for (i,c) in clips.iter().enumerate(){let track=ss.project.tracks.iter().find(|t|t.clips.iter().any(|d|d.id==c.id)).ok_or("LTC planned track disappeared")?;for d in &track.clips{if d.id==c.id{continue}let di=names.iter().position(|x|x==&d.id);if di.is_some_and(|j|j<i){continue}let start=starts[i];let other=di.map(|j|starts[j]).unwrap_or(d.start);if start<other+d.duration-1e-9&&other<start+c.duration-1e-9{return Err(format!("LTC placement would overlap clips '{}' and '{}' on the same track; move dailies onto separate tracks first",c.id,d.id));}}}
    // Reconfirm every original before transaction publication; do not touch
    // unrelated sources. Re-read only exact pinned originals already selected.
    for asset in assets.iter().collect::<BTreeSet<_>>(){crate::media_pins::verify_asset(&ss.project,asset)?;}
    if !dry{let mut next=ss.project.clone();for (name,start) in names.iter().zip(&starts){next.find_clip_mut(name).ok_or("LTC planned clip disappeared")?.start=*start;}crate::guard::check_project(&next,crate::guard::limits())?;ss.project=next;}
    let mut report=json!({"method":"recorded_audio_ltc","clip_ids":names,"dry_run":dry,"no_history":dry,"rate":rate,"audio_sample_rate":crate::audio::SR,"anchor_sample":anchor});
    report.as_object_mut().unwrap().extend(json!({"anchor_basis":if a.get("anchor_sample").is_some(){"explicit timeline sample"}else{"nearest sample of first selected clip start"},"anchor_rounding_residual_seconds":if a.get("anchor_sample").is_some(){0.}else{anchor as f64/sr-clips[0].start},"positions":positions,"evidence":evidence,"audio_clock_model":"calibrated common forward LTC codeword phase, stable measured native 48k sample window, constant offset only","camera_genlock_claimed":false,"drift_corrected":false,"note":"LTC synchronization does not mute timecode audio, change sound channels, infer physical camera/video exposure timing or correct recorder drift outside measured windows. Review actual picture and program-audio routing."}).as_object().unwrap().clone());
    Ok(report)
}

fn slice_angle(source:&Clip,start:f64,end:f64)->Result<Clip,String>{
    let d=start-source.start;let tail=source.start+source.duration-end;
    if d< -1e-8 || tail< -1e-8 || end<=start {return Err("multicam slice exceeds its original take".into());}
    let mut c=source.clone();c.start=start;c.duration=end-start;
    c.in_point+=d.max(0.);
    crate::keyframe::shift_clip_clock(&mut c,d.max(0.));
    if c.audio.fade_in>0.{c.audio.fade_in_offset+=d.max(0.);}
    if c.audio.fade_out>0.{c.audio.fade_out_offset+=tail.max(0.);}
    c.name=None; // the original unique handle remains on the persistent angle recipe
    Ok(c)
}

fn multicam_digest(clips:&[std::sync::Arc<Clip>])->Result<String,String>{
    let mut h=crate::deps::Sha256::new();
    h.update(&serde_json::to_vec(clips).map_err(|e|e.to_string())?);
    Ok(h.finish_hex())
}
fn generated_key(t:f64,angle:usize)->String{format!("{:016x}:{angle}",t.to_bits())}
fn angle_has_picture(p:&Project,c:&Clip)->bool{
    if c.props.get("audio_only").is_some_and(|v|v.at(0.)>=0.5){return false}
    let Source::Media{asset}=&c.source else{return false};
    p.assets.get(asset).is_some_and(|a|a.width>0&&a.height>0)
}

fn check_unbound(p:&Project,names:&[String])->Result<(),String>{
    // Consuming IDs would leave links, masks, grades, caption/take bindings
    // or an occlusion recipe pointing at no live clip.
    if p.links.iter().any(|l|names.contains(&l.clip_id)||names.contains(&l.driver_clip_id))
        || p.expr_scripts.iter().any(|e|names.contains(&e.clip_id)||names.iter().any(|id|e.script.contains(id)))
        || p.editorial.transcripts.values().any(|t|t.takes.iter().any(|k|k.source.clip_id.as_ref().is_some_and(|id|names.contains(id))))
        || p.editorial.cue_words.keys().any(|id|names.contains(id))
        || p.editorial.captions.values().any(|g|g.clips.iter().any(|id|names.contains(id)))
        || names.iter().any(|id|p.grade_scopes.clip_bindings.contains_key(id)||p.grade_scopes.groups.iter().any(|g|g.clips.contains(id)))
        || p.occluders.iter().any(|(id,o)|names.contains(id)||names.contains(&o.src)) {
        return Err("linked or externally graded takes must be baked/unlinked before multicam grouping or regeneration".into());
    }
    for c in crate::render::flat_clips(&p.tracks,0.) {
        if c.parent.as_ref().is_some_and(|id|names.contains(id)||names.contains(&c.id))
            || crate::model::clip_refs(&c).iter().any(|(_,id)|names.contains(id)||names.contains(&c.id)) {
            return Err("multicam would break a clip dependency; precompose or bake the referenced layer first".into());
        }
    }
    Ok(())
}
fn rebuild(ss:&mut Session,id:&str)->Result<(),String>{
    let mut g=ss.project.editorial.multicams.get(id).ok_or("no multicam")?.clone();
    if !g.native_audio_angles.is_empty(){return Err("legacy multicam rebuild cannot regenerate reviewed native recorder strips".into());}
    let mut made=vec![];let mut ids=std::collections::BTreeMap::new();
    for (i,(t,angle)) in g.switches.iter().enumerate(){
        let end=g.switches.get(i+1).map(|v|v.0).unwrap_or(g.duration);
        let mut c=slice_angle(g.angles.get(*angle).ok_or("invalid multicam angle recipe")?,g.start+t,g.start+end)?;
        let key=generated_key(*t,*angle);
        c.id=g.generated_ids.get(&key).cloned().unwrap_or_else(||ss.project.gen_id("clip"));
        ids.insert(key,c.id.clone());c.audio.mute=true;made.push(std::sync::Arc::new(c));
    }
    let mut audio=slice_angle(g.angles.get(g.audio_angle).ok_or("invalid fixed audio angle")?,g.start,g.start+g.duration)?;
    audio.id=g.generated_ids.get("audio").cloned().unwrap_or_else(||ss.project.gen_id("clip"));
    ids.insert("audio".into(),audio.id.clone());
    audio.props.insert("opacity".into(),Prop::new(0.));
    audio.props.insert("audio_only".into(),Prop::new(1.));
    // This strip is genuinely sound-only; its camera picture cannot run
    // effects, masks or grades that the user did not choose to view.
    audio.effects.clear();audio.mask=None;audio.grade_graph=None;
    made.push(std::sync::Arc::new(audio));
    g.generated_digest=Some(multicam_digest(&made)?);g.generated_ids=ids;
    ss.project.tracks.iter_mut().find(|t|t.id==g.track_id).ok_or("multicam track deleted")?.clips=made;
    ss.project.editorial.multicams.insert(id.to_owned(),g);
    Ok(())
}
fn add_multicam_inner(ss:&mut Session,a:&Value)->Result<Value,String>{
    let names=ids(a,"angles")?;
    if !(2..=16).contains(&names.len()){return Err("2..16 angles required".into());}
    let angles=standalone_dailies(&ss.project,&names)?;
    check_unbound(&ss.project,&names)?;
    if ss.project.tracks.iter().any(|t|t.clips.iter().any(|c|names.contains(&c.id))&&(t.muted||t.solo||ss.project.track_mix.contains_key(&t.id))) {
        return Err("multicam grouping would change track routing; flatten track mix or choose clean dailies tracks".into());
    }
    let fps=ss.project.fps;
    if !fps.is_finite()||fps<=0. {return Err("invalid project picture clock".into());}
    let overlap_start=angles.iter().map(|c|c.start).fold(0.,f64::max);
    let overlap_end=angles.iter().map(|c|c.start+c.duration).fold(f64::INFINITY,f64::min);
    // Keep every retained picture wholly inside the common half-open span.
    let first_frame=(overlap_start*fps-1e-7).ceil();
    let out_frame=(overlap_end*fps+1e-7).floor();
    let start=first_frame/fps;let end=out_frame/fps;
    if end<=start {return Err("angles have no whole-frame common synchronized interval".into());}
    let audio_angle=match a.get("audio_angle"){Some(v)=>v.as_u64().ok_or("audio_angle must be an integer")? as usize,None=>0};
    if audio_angle>=angles.len(){return Err("audio_angle out of range".into());}
    let initial=angles.iter().position(|c|angle_has_picture(&ss.project,c)).unwrap_or(0);
    let id=ss.project.gen_id("multicam");let tid=ss.project.gen_id("track");
    ss.project.editorial.multicams.insert(id.clone(),Multicam{
        track_id:tid.clone(),angles,switches:vec![(0.,initial)],audio_angle,native_audio_angles:vec![],retained_camera_availability:false,start,duration:end-start,
        grid_fps:Some(fps),generated_ids:Default::default(),generated_digest:None,
    });
    for t in &mut ss.project.tracks {t.clips.retain(|c|!names.contains(&c.id));}
    ss.project.tracks.push(Track{id:tid.clone(),clips:vec![],locked:false,muted:false,solo:false,name:id.clone()});
    rebuild(ss,&id)?;
    Ok(json!({"multicam_id":id,"track_id":tid,"start":start,"duration":end-start,
        "source_clips_moved":true,"audio_angle":audio_angle,"initial_video_angle":initial,
        "angle_ids":names,"first_picture_frame":first_frame as i64,"out_picture_frame":out_frame as i64,
        "head_trim_seconds":start-overlap_start,"tail_trim_seconds":overlap_end-end,"frame_grid_fps":fps}))
}
fn switch_angle_inner(ss:&mut Session,a:&Value)->Result<Value,String>{
    let id=str_arg(a,"multicam_id")?;
    let requested=num_arg(a,"t")?;
    let angle=a["angle"].as_u64().ok_or("zero-based integer angle required")? as usize;
    let mut g=ss.project.editorial.multicams.get(id).ok_or("no multicam")?.clone();
    if !g.native_audio_angles.is_empty(){return Err("reviewed native multicam must use plan_multicam_picture_range/apply_multicam_picture_range to preserve every fixed recorder strip".into());}
    let track=ss.project.tracks.iter().find(|t|t.id==g.track_id).ok_or("multicam track deleted")?;
    if track.locked{return Err("multicam track is locked".into());}
    if let Some(digest)=&g.generated_digest{
        if multicam_digest(&track.clips)?!=*digest{return Err("multicam generated track was manually edited; flatten it instead of replacing those edits".into());}
    }
    check_unbound(&ss.project,&track.clips.iter().map(|c|c.id.clone()).collect::<Vec<_>>())?;
    if !requested.is_finite()||angle>=g.angles.len()||requested<g.start||requested>=g.start+g.duration {
        return Err("angle or timeline time out of range".into());
    }
    if g.angles.iter().any(|c|angle_has_picture(&ss.project,c))&&!angle_has_picture(&ss.project,&g.angles[angle]){
        return Err("audio-only recorder cannot be switched onto the picture track".into());
    }
    let (t,frame)=if let Some(fps)=g.grid_fps{
        if fps!=ss.project.fps{return Err("multicam picture clock changed; flatten this cut first".into());}
        let f=(requested*fps).round()as i64;
        (f as f64/fps,Some(f))
    }else{(requested,None)};
    if t<g.start||t>=g.start+g.duration-1e-10{return Err("snapped switch is outside the common interval".into());}
    let lt=t-g.start;
    g.switches.retain(|v|(v.0-lt).abs()>1e-8);g.switches.push((lt,angle));
    g.switches.sort_by(|a,b|a.0.total_cmp(&b.0));g.switches.dedup_by(|a,b|a.1==b.1);
    ss.project.editorial.multicams.insert(id.to_owned(),g);rebuild(ss,id)?;
    Ok(json!({"ok":true,"audio":"continuous fixed audio angle","actual_t":t,"picture_frame":frame,"requested_t":requested}))
}
fn list_multicam(ss: &mut Session, _: &Value) -> Result<Value, String> {
    Ok(json!(ss.project.editorial.multicams))
}

/// FEATURES.md "multicam: ... multicam to flat". Bakes the group's current cut (whatever `rebuild` last
/// wrote to its track, from add_multicam/switch_angle) into plain timeline clips by discarding the group's
/// own metadata (angles, switches, audio_angle) from `editorial.multicams`; the track and its clips are
/// untouched -- only the *ability to switch_angle it again* is gone. That is the whole point: switch_angle
/// calls `rebuild`, which replaces the track's clips wholesale, silently destroying any manual trim/effect/
/// grade someone added to those clips after the last switch. Flattening is how you say "this cut is final,
/// stop regenerating this track" before doing manual work on it.
fn flatten_multicam_inner(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "multicam_id")?;
    let g = ss.project.editorial.multicams.get(id).ok_or("no multicam")?.clone();
    if let Some(name) = a.get("track_name") {
        let name = name.as_str().ok_or("track_name must be a string")?;
        if name.is_empty() { return Err("track_name must not be empty".into()); }
        let tr = ss.project.tracks.iter_mut().find(|t| t.id == g.track_id).ok_or("multicam track deleted")?;
        tr.name = name.to_string();
    }
    ss.project.editorial.multicams.remove(id);
    let clip_count = ss.project.tracks.iter().find(|t| t.id == g.track_id).map(|t| t.clips.len()).unwrap_or(0);
    Ok(json!({"ok": true, "track_id": g.track_id, "clip_count": clip_count, "angle_count": g.angles.len(), "switch_count": g.switches.len()}))
}
fn flatten_multicam(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let before = ss.project.clone();
    match flatten_multicam_inner(ss, a) {
        Ok(v) => Ok(v),
        Err(e) => {
            ss.project = before;
            Err(e)
        }
    }
}
pub fn commands() -> Vec<Command> {
    vec![
 Command{name:"add_captions",description:"Create editable timed caption group using existing SRT importer/transcriber. Presets subtitle|boxed|yellow. Burn-in on by default.",mutates:true,schema:obj(vec![("track_id",s("unlocked track")),("source",json!({"type":"string","enum":["srt","transcribe"]})),("path",s("SRT or media path")),("out_srt",s("required for transcribe")),("model",s("Whisper model")),("style",s("subtitle|boxed|yellow")),("font",s("TTF path")),("size",n("pixel size")),("y",n("vertical offset pixels"))],&["track_id","source","path"]),run:add_captions},
 Command{name:"add_caption_cues",description:"Captions from cues written inline, no file: cues [{start,end,text}] in timeline seconds. Same presets, checks and editing as add_captions.",mutates:true,schema:obj(vec![("track_id",s("unlocked track")),("cues",json!({"type":"array","description":"in time order, not overlapping; text may hold \\n line breaks","items":{"type":"object","properties":{"start":{"type":"number","description":"timeline seconds"},"end":{"type":"number","description":"timeline seconds"},"text":{"type":"string"}},"required":["start","end","text"]}})),("style",s("subtitle|boxed|yellow")),("font",s("TTF path")),("size",n("pixel size")),("y",n("vertical offset pixels from centre, + is down"))],&["track_id","cues"]),run:add_caption_cues},
 Command{name:"list_captions",description:"List editable caption groups and cue clip IDs.",mutates:false,schema:obj(vec![],&[]),run:list_captions},
 Command{name:"set_caption_style",description:"Apply caption preset to every cue; optional size/y overrides.",mutates:true,schema:obj(vec![("caption_id",s("group")),("style",s("subtitle|boxed|yellow")),("size",n("px")),("y",n("px"))],&["caption_id","style"]),run:set_caption_style},
 Command{name:"edit_caption",description:"Edit caption text, timeline start, or duration.",mutates:true,schema:obj(vec![("clip_id",s("cue")),("text",s("caption text")),("start",n("timeline seconds")),("duration",n("seconds"))],&["clip_id"]),run:edit_caption},
 Command{name:"burn_in",description:"Enable/disable caption group's presence in preview and exports without deleting cues.",mutates:true,schema:obj(vec![("caption_id",s("group")),("enabled",json!({"type":"boolean"}))],&["caption_id","enabled"]),run:burn_in},
 Command{name:"add_audio_effect",description:"Append an audio effect. FilmCraft's in-process DSP (no ffmpeg): parametric_eq, simple_eq, gate, pitch_shifter, dereverb, speech_enhance, multiband_compressor, tube_compressor, mastering, vocal_enhancer, click_remover, convolution_reverb, stereo_width, distortion and more (params: the effect's ids, dots as underscores; an unknown name lists them with ranges), plus compressor_dsp, reverb_dsp, denoise_dsp, deesser_dsp, limiter_dsp, dehum_dsp, delay_dsp, flanger_dsp, phaser_dsp. Also validated ffmpeg EQ/compressor/deesser/reverb/denoise/noise_gate/limiter, dehum (mains hum notches at 50/60 Hz and harmonics), delay (fading repeats), bandpass (telephone/radio voice), chorus, flanger, phaser, declick (clicks and crackle) and tremolo, or raw biquad (DFII transposed f64 state), fir and stereo mix_matrix. Raw defaults identity; no normalization/clamping. Render/export uses validated FFmpeg filters (noise_gate -> agate, limiter -> alimiter) plus CPU reverb. Reverb is stereo damped-comb/allpass Schroeder; tail cropped to clip duration, reverb applied after FFmpeg effects.",mutates:true,schema:obj(vec![("clip_id",s("media clip")),("kind",json!({"type":"string","enum":KINDS.iter().map(|k| k.to_string()).chain(dsp_kinds().into_iter().map(|k| k.0)).collect::<Vec<_>>()})),("params",json!({"type":"object","additionalProperties":true}))],&["clip_id","kind"]),run:add_audio_effect},
 Command{name:"remove_audio_effect",description:"Remove effect by zero-based index.",mutates:true,schema:obj(vec![("clip_id",s("clip")),("effect_index",json!({"type":"integer","minimum":0}))],&["clip_id","effect_index"]),run:remove_audio_effect},
 Command{name:"set_audio_pan",description:"Stereo balance -1 left to +1 right; attenuates opposite channel.",mutates:true,schema:obj(vec![("clip_id",s("clip")),("pan",n("-1..1"))],&["clip_id","pan"]),run:set_audio_pan},
 Command{name:"measure_loudness",description:"EBU R128 integrated stereo LUFS and sample peak, plus optional momentary/short-term LUFS curve, loudness range and clipped-sample count. Optional clip_id measures decoded post filters/pre gain; absent measures final timeline mix. Silence or <400ms LUFS returns null. true_peak=true adds 4x sinc reconstruction peak estimate (not certified): BS.1770-4 Annex 2 style 4x oversampling with a 64-tap-per-phase Blackman-windowed sinc, dBTP. curve=momentary|short_term|both adds loudness_curve: ungated EBU Tech 3341 momentary (400 ms) and/or short-term (3 s) LUFS readings every hop_s (0.1..3 s, default 0.1) with each series' max_lufs; payload is about 10 readings per second per series at the default (a 5-min clip is about 3000 per series, ~60 KB), so pass a larger hop_s or max_points (raises hop_s so each series holds at most that many readings) to keep it small. lra=true adds loudness_range per EBU Tech 3342: 3 s readings every lra_hop_s (default 0.1), gates -70 LUFS absolute and -20 LU relative, lra_lu = 95th minus 10th percentile, plus low_lufs/high_lufs. clip_threshold_dbfs (-60..0) adds clipping: channel samples and stereo frames at or above that level. Raw numbers only, no compliance verdict; reference values, not applied: EBU R128 -23 LUFS, streaming about -14 LUFS, -1 dBTP ceiling. Without these arguments the output is unchanged from v5.",mutates:false,schema:obj(vec![("clip_id",s("optional clip")),("true_peak",json!({"type":"boolean","default":false})),("curve",json!({"type":"string","enum":["momentary","short_term","both"],"description":"adds loudness_curve: EBU Tech 3341 momentary (400 ms) / short-term (3 s) LUFS series"})),("hop_s",json!({"type":"number","minimum":0.1,"maximum":3,"description":"curve reading spacing seconds, 0.01 s steps, default 0.1"})),("max_points",json!({"type":"integer","minimum":10,"maximum":100000,"description":"cap readings per curve series; raises hop_s to fit"})),("lra",json!({"type":"boolean","default":false,"description":"adds loudness_range (EBU Tech 3342)"})),("lra_hop_s",json!({"type":"number","minimum":0.1,"maximum":3,"description":"short-term reading spacing for LRA seconds, default 0.1"})),("clip_threshold_dbfs",json!({"type":"number","minimum":-60,"maximum":0,"description":"adds clipping: samples and frames with |x| at or above this level"}))],&[]),run:measure_loudness},
 Command{name:"normalize_loudness",description:"Replace clip volume with measured loudness gain. Rejects sample peaks over -1dBFS; target -36..-5 LUFS. Remeasure final timeline after mix.",mutates:true,schema:obj(vec![("clip_id",s("clip")),("target_lufs",n("default -14"))],&["clip_id"]),run:normalize_loudness},
 Command{name:"auto_duck",description:"Duck a music track under dialogue: detect rms or speech (VAD) on the under track, or explicit speech_windows; amount_db, attack/release/hold s.",mutates:true,schema:obj(vec![("track",s("target music track")),("under",s("dialogue track for RMS detection; omit with speech_windows")),("speech_windows",json!({"type":"array","items":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2},"description":"Optional 0..1000 ABSOLUTE timeline-second [start,end] speech windows; sorted/merged, clamped to TARGET clip extents. under and threshold_db are ignored if supplied. Empty list removes the previous duck envelope (unity), never RMS fallback. No RMS decode; exact relative gain during windows, linear attack pre-roll/release post-roll, preserves volume"})),("amount_db",n("-60..0 default -12")),("threshold_db",n("default -35")),("attack",n("seconds default .1")),("release",n("seconds default .3")),("detect",json!({"type":"string","enum":["rms","speech"],"description":"under-track detection; speech = VAD, ignores room tone/hiss; default rms"})),("hold",n("seconds 0..5 the duck stays down after the voice stops; default 0")),("curve",json!({"type":"string","enum":["linear","smooth"],"description":"ramp shape: linear (default) or smooth (eased S curve, no audible corner)"}))],&["track"]),run:auto_duck},
 Command{name:"inspect_ltc",description:"Decode verified forward SMPTE audio LTC from one explicit native PCM channel and exact recorded sample interval. Requires pinned original and explicit rational rate/drop, checks actual continuous audio packet clocks and BMC lock; reports stable codeword phase, residual and measured drift. No camera genlock or audio edits.",mutates:false,schema:obj(vec![("asset_id",s("pinned original registered PCM media asset")),("channel",json!({"type":"integer","minimum":0,"maximum":7})),("fps_num",json!({"type":"integer"})),("fps_den",json!({"type":"integer"})),("drop_frame",json!({"type":"boolean"})),("start_sample",json!({"type":"integer","minimum":0,"default":0})),("sample_count",json!({"type":"integer","minimum":24000,"maximum":2880000,"default":480000})),("return_words",json!({"type":"boolean","default":false}))],&["asset_id","channel","fps_num","fps_den","drop_frame"]),run:inspect_ltc},
 Command{name:"sync_ltc_clips",description:"Align independent dailies using actual recorded audio LTC word phase on the native 48 kHz sample lattice. Requires full original pins, same explicit rational LTC rate/drop, one explicit channel and calibrated delay per clip. Rejects unstable/discontinuous or ambiguous clocks; dry_run previews exact sample positions. No genlock inference or automatic LTC muting.",mutates:true,schema:obj(vec![("clip_ids",json!({"type":"array","items":{"type":"string"},"minItems":2,"maxItems":16})),("channels",json!({"type":"array","items":{"type":"integer","minimum":0,"maximum":7}})),("signal_delay_samples",json!({"type":"array","items":{"type":"integer","minimum":-48000,"maximum":48000},"description":"per recording, positive observed LTC delay relative to physical reference; 0 explicitly assumes no relative delay"})),("fps_num",json!({"type":"integer"})),("fps_den",json!({"type":"integer"})),("drop_frame",json!({"type":"boolean"})),("analysis_samples",json!({"type":"integer","minimum":24000,"maximum":2880000,"default":480000})),("anchor_sample",json!({"type":"integer","minimum":0,"description":"timeline sample for earliest synchronized clip; default nearest sample of first selected clip start"})),("dry_run",json!({"type":"boolean","default":false}))],&["clip_ids","channels","signal_delay_samples","fps_num","fps_den","drop_frame"]),run:sync_ltc_clips},
 Command{name:"sync_clips",description:"Align 1x media by sample-rate waveform correlation or supplied/recorded SMPTE. Waveform matching checks competing peaks and clock consistency; timecodes support per-source rates. Shifts starts on the 48 kHz lattice; preserves source in-points; reports measured evidence and picture-grid residual. dry_run does not edit.",mutates:true,schema:obj(vec![("clip_ids",json!({"type":"array","items":{"type":"string"},"minItems":2,"maxItems":16})),("by",json!({"type":"string","enum":["audio","timecode","recorded_timecode"]})),("timecodes",json!({"type":"array","items":{"type":"string"}})),("fps",n("explicit default label rate; integer or supported NTSC fractional")),("timecode_rates",json!({"type":"array","items":{"type":"number"}})),("drop_frame",json!({"type":"boolean"})),("channels",json!({"type":"array","items":{"type":["integer","null"],"minimum":0,"maximum":1},"description":"Per clip: null auto-selects dominant mono/stereo channel; 0=L,1=R"})),("window",n("1..60s default30")),("max_offset",n(".05..10s default5")),("min_correlation",n("default .75")),("dry_run",json!({"type":"boolean","default":false}))],&["clip_ids","by"]),run:sync_clips},
 Command{name:"add_multicam",description:"Move 2..16 synchronized media takes into a persistent multicam group. Whole-frame common interval, first picture angle, fixed audio angle; original angles retained. Generates normal timeline clips for all exports.",mutates:true,schema:obj(vec![("angles",json!({"type":"array","items":{"type":"string"}})),("audio_angle",json!({"type":"integer","minimum":0}))],&["angles"]),run:add_multicam},
 Command{name:"switch_angle",description:"Switch multicam video at the nearest project picture frame to absolute t. Continuous audio remains fixed with stable unchanged segment IDs. Refuses to overwrite hand-edited generated clips.",mutates:true,schema:obj(vec![("multicam_id",s("group")),("t",n("absolute timeline seconds")),("angle",json!({"type":"integer","minimum":0}))],&["multicam_id","t","angle"]),run:switch_angle},
 Command{name:"list_multicam",description:"Read multicam groups, angle recipes and switches.",mutates:false,schema:obj(vec![],&[]),run:list_multicam},
 Command{name:"flatten_multicam",description:"Bake a multicam group's current cut into plain timeline clips and discard the group. switch_angle can no longer rebuild/replace them afterwards.",mutates:true,schema:obj(vec![("multicam_id",s("group")),("track_name",s("optional: rename the now-plain track"))],&["multicam_id"]),run:flatten_multicam},
]
}

fn add_captions(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let before = ss.project.clone();
    match add_captions_inner(ss, a) {
        Ok(v) => Ok(v),
        Err(e) => {
            ss.project = before;
            Err(e)
        }
    }
}

fn add_caption_cues(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let before = ss.project.clone();
    match add_caption_cues_inner(ss, a) {
        Ok(v) => Ok(v),
        Err(e) => {
            ss.project = before;
            Err(e)
        }
    }
}

fn set_caption_style(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let before = ss.project.clone();
    match set_caption_style_inner(ss, a) {
        Ok(v) => Ok(v),
        Err(e) => {
            ss.project = before;
            Err(e)
        }
    }
}

fn edit_caption(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let before = ss.project.clone();
    match edit_caption_inner(ss, a) {
        Ok(v) => Ok(v),
        Err(e) => {
            ss.project = before;
            Err(e)
        }
    }
}

fn burn_in(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let before = ss.project.clone();
    match burn_in_inner(ss, a) {
        Ok(v) => Ok(v),
        Err(e) => {
            ss.project = before;
            Err(e)
        }
    }
}

fn add_audio_effect(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let before = ss.project.clone();
    match add_audio_effect_inner(ss, a) {
        Ok(v) => Ok(v),
        Err(e) => {
            ss.project = before;
            Err(e)
        }
    }
}

fn remove_audio_effect(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let before = ss.project.clone();
    match remove_audio_effect_inner(ss, a) {
        Ok(v) => Ok(v),
        Err(e) => {
            ss.project = before;
            Err(e)
        }
    }
}

fn set_audio_pan(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let before = ss.project.clone();
    match set_audio_pan_inner(ss, a) {
        Ok(v) => Ok(v),
        Err(e) => {
            ss.project = before;
            Err(e)
        }
    }
}

fn normalize_loudness(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let before = ss.project.clone();
    match normalize_loudness_inner(ss, a) {
        Ok(v) => Ok(v),
        Err(e) => {
            ss.project = before;
            Err(e)
        }
    }
}

fn auto_duck(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let before = ss.project.clone();
    match auto_duck_inner(ss, a) {
        Ok(v) => Ok(v),
        Err(e) => {
            ss.project = before;
            Err(e)
        }
    }
}

fn sync_clips(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let before = ss.project.clone();
    match sync_clips_inner(ss, a) {
        Ok(v) => Ok(v),
        Err(e) => {
            ss.project = before;
            Err(e)
        }
    }
}

fn add_multicam(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let before = ss.project.clone();
    match add_multicam_inner(ss, a) {
        Ok(v) => Ok(v),
        Err(e) => {
            ss.project = before;
            Err(e)
        }
    }
}

fn switch_angle(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let before = ss.project.clone();
    match switch_angle_inner(ss, a) {
        Ok(v) => Ok(v),
        Err(e) => {
            ss.project = before;
            Err(e)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::dispatch;
    fn call(s: &mut Session, n: &str, a: Value) -> Value {
        dispatch(s, n, &a).unwrap()
    }
    fn track(s: &mut Session) -> String {
        call(s, "add_track", json!({}))["track_id"]
            .as_str()
            .unwrap()
            .into()
    }
    fn media(s: &mut Session, t: &str, path: &str, start: f64, duration: f64) -> String {
        let a = call(s, "import_media", json!({"path":path}))["asset_id"].clone();
        call(s,"add_clip",json!({"track_id":t,"source_type":"media","asset_id":a,"start":start,"duration":duration}))["clip_id"].as_str().unwrap().into()
    }
    fn fixture(name: &str, src: &str) -> String {
        let p = std::env::temp_dir().join(format!("kimo-gap4-{}-{name}-{}.wav",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())).to_string_lossy().into_owned();
        assert!(std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", src, "-ac", "2", &p])
            .status()
            .unwrap()
            .success());
        p
    }
    #[test]
    fn caption_timing_style_edit_burnin_undo_and_reload() {
        let mut s = Session::new();
        let t = track(&mut s);
        let path = std::env::temp_dir().join(format!("gap4-caption-{}-{}.srt",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())).to_string_lossy().into_owned();
        std::fs::write(&path,"1\n00:00:00,000 --> 00:00:01,500\nHello Kimo\n\n2\n00:00:01,500 --> 00:00:03,000\nSecond line\n").unwrap();
        let v = call(
            &mut s,
            "add_captions",
            json!({"track_id":t,"source":"srt","path":path,"style":"boxed"}),
        );
        let group = v["caption_id"].as_str().unwrap();
        let cue = v["clip_ids"][0].as_str().unwrap();
        assert_eq!(s.project.find_clip(cue).unwrap().duration, 1.5);
        let undo = s.undo.len();
        call(
            &mut s,
            "edit_caption",
            json!({"clip_id":cue,"text":"Edited","start":0.25,"duration":1.}),
        );
        assert_eq!(s.undo.len(), undo + 1);
        call(
            &mut s,
            "burn_in",
            json!({"caption_id":group,"enabled":false}),
        );
        assert!(!crate::editorial::caption_visible(&s.project, cue));
        let saved = serde_json::to_string(&s.project).unwrap();
        let reloaded: Project = serde_json::from_str(&saved).unwrap();
        assert!(!crate::editorial::caption_visible(&reloaded, cue));
        call(&mut s, "undo", json!({}));
        assert!(crate::editorial::caption_visible(&s.project, cue));
        let before = serde_json::to_value(&s.project).unwrap();
        assert!(dispatch(
            &mut s,
            "set_caption_style",
            &json!({"caption_id":group,"style":"nope"})
        )
        .is_err());
        assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
        std::fs::remove_file(path).unwrap();
    }
    // Newer FFmpeg builds can print the null muxer summary *after* the
    // loudnorm JSON. Extract exactly one valid input_i record rather than
    // pretending the entire stderr suffix is a standalone JSON document.
    fn ffmpeg_input_lufs(text: &str) -> Result<f64, String> {
        let mut records = text.match_indices('{').filter_map(|(start, _)| {
            let v = serde_json::Deserializer::from_str(&text[start..])
                .into_iter::<Value>()
                .next()?
                .ok()?;
            v.get("input_i")?.as_str()?.parse::<f64>().ok()
        });
        let value = records.next().ok_or("no loudnorm input_i JSON record")?;
        if !value.is_finite() || records.next().is_some() {
            return Err("nonfinite or ambiguous loudnorm input_i record".into());
        }
        Ok(value)
    }
    #[test]
    fn loudnorm_json_oracle_accepts_trailing_ffmpeg_stats_not_ambiguous_records() {
        let json = r#"{ "input_i": "-21.07", "input_tp": "-17.0" }"#;
        let text = format!("[Parsed_loudnorm_0 @ 123]\r\n{json}\r\n[out#0/null @ 456] video:0KiB audio:188KiB\r\n");
        assert_eq!(ffmpeg_input_lufs(&text).unwrap(), -21.07);
        assert!(ffmpeg_input_lufs(&format!("{json}\n{json}")).is_err());
        assert!(ffmpeg_input_lufs(r#"{ "input_i": "-inf" }"#).is_err());
        assert!(ffmpeg_input_lufs("no measurements").is_err());
    }
    #[test]
    fn audio_effects_execute_pan_and_loudness_matches_ffmpeg() {
        let path = fixture("tone", "sine=frequency=1000:sample_rate=48000:duration=2");
        let mut s = Session::new();
        let t = track(&mut s);
        let c = media(&mut s, &t, &path, 0., 2.);
        let measured = call(&mut s, "measure_loudness", json!({"clip_id":c}))["integrated_lufs"]
            .as_f64()
            .unwrap();
        let out = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "info",
                "-i",
                &path,
                "-af",
                "loudnorm=I=-14:print_format=json",
                "-f",
                "null",
                "-",
            ])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "FFmpeg loudnorm oracle failed: {text}");
        let expected = ffmpeg_input_lufs(&text).unwrap_or_else(|e| panic!("{e}: {text}"));
        assert!(
            (measured - expected).abs() < 0.15,
            "ours {measured}, ffmpeg {expected}"
        );
        for kind in ["eq", "compressor", "deesser", "reverb", "denoise"] {
            call(&mut s, "add_audio_effect", json!({"clip_id":c,"kind":kind}));
            let pcm = clip_pcm(&s, &c).unwrap();
            assert!(!pcm.is_empty());
            assert!(pcm.iter().all(|v| v.is_finite()));
        }
        call(&mut s, "set_audio_pan", json!({"clip_id":c,"pan":-1.}));
        let pcm = crate::audio::mix_strict(&s.project).unwrap();
        assert!(pcm.chunks_exact(2).all(|v| v[1] == 0.));
        assert!(pcm.iter().any(|v| *v != 0.));
        let before = serde_json::to_value(&s.project).unwrap();
        assert!(dispatch(
            &mut s,
            "add_audio_effect",
            &json!({"clip_id":c,"kind":"eq","params":{"frequency":0.}})
        )
        .is_err());
        assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn noise_gate_attenuates_a_quiet_tone_more_than_a_loud_one() {
        // A tone well below threshold_db should come out quieter (relative to input) than the same tone above it.
        let quiet_path = fixture("gate-quiet", "sine=frequency=440:sample_rate=48000:duration=1,volume=0.113");
        let loud_path = fixture("gate-loud", "sine=frequency=440:sample_rate=48000:duration=1,volume=5.657");
        let mut s = Session::new();
        let t = track(&mut s);
        let quiet = media(&mut s, &t, &quiet_path, 0., 1.);
        let loud = media(&mut s, &t, &loud_path, 0., 1.);
        let rms = |pcm: &[f32]| -> f64 { (pcm.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / pcm.len().max(1) as f64).sqrt() };
        let before_quiet = rms(&clip_pcm(&s, &quiet).unwrap());
        let before_loud = rms(&clip_pcm(&s, &loud).unwrap());
        call(&mut s, "add_audio_effect", json!({"clip_id":quiet,"kind":"noise_gate","params":{"threshold_db":-20.0,"range_db":-80.0,"attack_ms":1.0,"release_ms":1.0}}));
        call(&mut s, "add_audio_effect", json!({"clip_id":loud,"kind":"noise_gate","params":{"threshold_db":-20.0,"range_db":-80.0,"attack_ms":1.0,"release_ms":1.0}}));
        let after_quiet = rms(&clip_pcm(&s, &quiet).unwrap());
        let after_loud = rms(&clip_pcm(&s, &loud).unwrap());
        // the loud tone (above threshold) should pass through close to its original level...
        assert!(after_loud / before_loud.max(1e-9) > 0.7, "loud tone over-attenuated: {after_loud} vs {before_loud}");
        // ...while the quiet tone (below threshold) should be attenuated much more
        assert!(after_quiet / before_quiet.max(1e-9) < 0.3, "quiet tone not gated: {after_quiet} vs {before_quiet}");
        std::fs::remove_file(&quiet_path).ok(); std::fs::remove_file(&loud_path).ok();
    }
    #[test]
    fn limiter_never_lets_the_peak_exceed_its_ceiling_and_the_ceiling_is_a_real_knob() {
        // ffmpeg's alimiter has a gotcha: its default auto-level ("level=true") renormalizes the output and the
        // configured `limit` stops being an actual ceiling at all (measured directly: peak came out the same
        // regardless of limit, with the default). Our wrapper passes level=0 so ceiling_db is a genuine brickwall;
        // this test pins both properties: the ceiling is never exceeded, AND raising it actually raises the peak.
        let path = fixture("limit-hot", "sine=frequency=1000:sample_rate=48000:duration=1,volume=10.5");
        let peak_at = |ceiling_db: f64| -> f32 {
            let mut s = Session::new();
            let t = track(&mut s);
            let c = media(&mut s, &t, &path, 0., 1.);
            call(&mut s, "add_audio_effect", json!({"clip_id":c,"kind":"limiter","params":{"ceiling_db":ceiling_db,"attack_ms":5.0,"release_ms":50.0}}));
            clip_pcm(&s, &c).unwrap().iter().fold(0.0f32, |m, v| m.max(v.abs()))
        };
        let before_peak = { let mut s = Session::new(); let t = track(&mut s); let c = media(&mut s, &t, &path, 0., 1.); clip_pcm(&s, &c).unwrap().iter().fold(0.0f32, |m, v| m.max(v.abs())) };
        assert!(before_peak > 0.9, "fixture should be near full scale, got {before_peak}");
        for ceiling_db in [-1.0, -3.0, -6.0, -12.0, -20.0] {
            let ceiling_lin = 10f64.powf(ceiling_db / 20.0) as f32;
            let p = peak_at(ceiling_db);
            assert!(p <= ceiling_lin + 1e-4, "ceiling_db={ceiling_db}: peak {p} exceeded ceiling {ceiling_lin}");
        }
        let loose = peak_at(-1.0); let tight = peak_at(-20.0);
        assert!(loose > tight * 2.0, "raising ceiling_db should raise the output peak: loose={loose} tight={tight}");
        std::fs::remove_file(&path).ok();
    }
    #[test]
    fn normalize_hits_target_and_preserves_silence_errors() {
        let path = fixture(
            "normalize",
            "sine=frequency=440:sample_rate=48000:duration=2",
        );
        let mut s = Session::new();
        let t = track(&mut s);
        let c = media(&mut s, &t, &path, 0., 2.);
        call(
            &mut s,
            "normalize_loudness",
            json!({"clip_id":c,"target_lufs":-18.}),
        );
        let l = call(&mut s, "measure_loudness", json!({}))["integrated_lufs"]
            .as_f64()
            .unwrap();
        assert!((l + 18.).abs() < 0.05);
        std::fs::remove_file(path).unwrap();
        assert!(loudness(&vec![0.; 48000]).is_none());
        assert!(loudness(&[0.; 2]).is_none());
    }
    #[test]
    fn multicam_timecode_switch_audio_and_roundtrip() {
        let path = fixture(
            "multicam",
            "sine=frequency=440:sample_rate=48000:duration=3",
        );
        let mut s = Session::new();
        let t1 = track(&mut s);
        let t2 = track(&mut s);
        let a = media(&mut s, &t1, &path, 0., 3.);
        let b = media(&mut s, &t2, &path, 0., 3.);
        call(
            &mut s,
            "sync_clips",
            json!({"clip_ids":[a,b],"by":"timecode","fps":30,"timecodes":["01:00:00:00","01:00:00:15"]}),
        );
        assert_eq!(s.project.find_clip(&b).unwrap().start, 0.5);
        let m = call(&mut s, "add_multicam", json!({"angles":[a,b]}));
        let id = m["multicam_id"].as_str().unwrap();
        call(
            &mut s,
            "switch_angle",
            json!({"multicam_id":id,"t":1.5,"angle":1}),
        );
        let g = &s.project.editorial.multicams[id];
        assert_eq!(g.switches, vec![(0., 0), (1., 1)]);
        let tr = s
            .project
            .tracks
            .iter()
            .find(|t| t.id == g.track_id)
            .unwrap();
        assert_eq!(tr.clips.len(), 3);
        assert_eq!(tr.clips[0].in_point, 0.5);
        assert_eq!(tr.clips[1].in_point, 1.);
        assert!(tr.clips[..2].iter().all(|c| c.audio.mute));
        assert!(!tr.clips[2].audio.mute);
        let pcm = crate::audio::mix_strict(&s.project).unwrap();
        assert!(pcm.iter().any(|v| *v != 0.));
        let p: Project = serde_json::from_str(&serde_json::to_string(&s.project).unwrap()).unwrap();
        assert_eq!(p.editorial.multicams[id].switches, g.switches);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn ducking_separate_envelope_reduces_music() {
        let path = fixture("duck", "sine=frequency=400:sample_rate=48000:duration=2");
        let mut s = Session::new();
        let music = track(&mut s);
        let speech = track(&mut s);
        let c = media(&mut s, &music, &path, 0., 2.);
        media(&mut s, &speech, &path, 0.5, 1.);
        call(
            &mut s,
            "auto_duck",
            json!({"track":music,"under":speech,"threshold_db":-40.}),
        );
        let c = s.project.find_clip(&c).unwrap();
        assert_eq!(c.audio.volume.base, 1.);
        assert!(c.audio.duck_gain.at(1.) < 0.3);
        assert!(c.audio.duck_gain.at(0.1) > 0.99);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn registry_names_unique_and_old_project_compatible() {
        let reg = crate::commands::registry();
        let names: Vec<_> = reg.iter().map(|c| c.name).collect();
        assert_eq!(names.iter().collect::<BTreeSet<_>>().len(), names.len());
        let mut v = serde_json::to_value(Project::default()).unwrap();
        v.as_object_mut().unwrap().remove("editorial");
        let p: Project = serde_json::from_value(v).unwrap();
        assert!(p.editorial.captions.is_empty());
    }
}
#[cfg(test)]
mod more_tests {
    use super::*;
    use crate::commands::dispatch;
    #[test]
    fn schroeder_impulse_diffuse_and_finite() {
        let mut pcm = vec![0.; 48000 * 2];
        pcm[0] = 1.;
        pcm[1] = 1.;
        crate::editorial::reverb(&mut pcm, 0.7, 60.);
        assert!(pcm.iter().all(|v| v.is_finite()));
        let hits = pcm.iter().skip(4000).filter(|v| v.abs() > 1e-5).count();
        assert!(hits > 1000, "diffusion: {hits}");
        assert!(pcm.chunks_exact(2).any(|s| (s[0] - s[1]).abs() > 0.001));
    }
    #[test]
    fn sync_actual_modulated_audio() {
        let path = std::env::temp_dir().join(format!("gap4-sync-{}-{}.wav",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())).to_string_lossy().into_owned();
        let pcm: Vec<f32> = (0..48000 * 3)
            .flat_map(|i| {
                let hop = i / 240;
                let amplitude =
                    ((hop as f64 * 12.9898).sin() * 43758.5453).fract().abs() as f32 * 0.5;
                let x = (i as f32 * std::f32::consts::TAU * 440. / 48000.).sin() * amplitude;
                [x, x]
            })
            .collect();
        crate::audio::write_wav(&path, &pcm).unwrap();
        let mut s = Session::new();
        let t = dispatch(&mut s, "add_track", &json!({})).unwrap()["track_id"].clone();
        let asset =
            dispatch(&mut s, "import_media", &json!({"path":path})).unwrap()["asset_id"].clone();
        let mut ids = vec![];
        for ip in [0., 0.35] {
            ids.push(dispatch(&mut s,"add_clip",&json!({"track_id":t,"source_type":"media","asset_id":asset,"start":0.,"duration":2.,"in_point":ip})).unwrap()["clip_id"].clone());
        }
        let v = dispatch(
            &mut s,
            "sync_clips",
            &json!({"clip_ids":ids,"by":"audio","max_offset":0.5}),
        )
        .unwrap();
        assert!((v["offsets_seconds"][1].as_f64().unwrap() - 0.35).abs() <= 0.005);
        std::fs::remove_file(path).unwrap();
    }
}
