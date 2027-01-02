//! AAF (Avid Media Composer, Pro Tools, Premiere, Resolve) and OMF 2.0 (audio post) through craft-libs' craft-aaf
//! (MIT OR Apache-2.0, vendored in third_party/craft-libs). export_aaf writes the edit (picture and sound tracks, clip
//! gain, dissolves, markers; OMF is sound only) with the media referenced by path; import_aaf places a document's
//! first composition on new kimo tracks.
use super::kit::*;
#[path = "aaf_tools/audio_post.rs"]
mod audio_post;
#[path = "aaf_tools/audio_ingest.rs"]
mod audio_ingest;
#[path = "aaf_tools/verified_external_edit.rs"]
pub(crate) mod verified_external_edit;
use crate::model::Source as KSource;
use craft_aaf::model::{CClip, CItem, CKind, CMarker, CTrack, CTransition, Composition, Document, Gain, Source};
use craft_timeline::time::{FrameRate, Tick, TICKS_PER_SECOND};
use craft_timeline::Report;
use std::collections::{HashMap, HashSet};
use super::interchange_tools::{legacy_audio_routes, LegacyAudioRoutes};

fn tk(s: f64) -> Tick { Tick((s * TICKS_PER_SECOND as f64).round() as i64) }
fn secs(t: Tick) -> f64 { t.0 as f64 / TICKS_PER_SECOND as f64 }
fn notes(r: &Report, out: &mut Vec<String>) { for e in &r.entries { out.push(if e.count > 1 { format!("{} (x{})", e.message, e.count) } else { e.message.clone() }); } }
const ID: craft_aaf::Identity<'static> = craft_aaf::Identity { company: "kimo", product: "kimo", version: env!("CARGO_PKG_VERSION"), platform: std::env::consts::OS,
    product_id: [0x6b, 0x69, 0x6d, 0x6f, 0x2d, 0x61, 0x61, 0x66, 0x2d, 0x65, 0x78, 0x70, 0x6f, 0x72, 0x74, 0x31] };

fn to_doc(p: &crate::model::Project, routes: &LegacyAudioRoutes, out: &mut Vec<String>) -> Document {
    let rate = FrameRate::from_f64(if p.fps > 0.0 { p.fps } else { 30.0 });
    let mut doc = Document::default(); let mut src: HashMap<(String, bool, bool), usize> = HashMap::new();
    // Distinct source master mobs for independent audio and compound
    // picture/sound. Same filename and clock are NOT evidence of linkage.
    let mut source = |doc: &mut Document, path: &str, a: &crate::model::Asset, pic: bool, independent: bool| -> usize {
        *src.entry((path.to_string(), pic, independent)).or_insert_with(|| { doc.sources.push(Source { key: format!("kimo:{}:{path}",if independent{"independent-audio"}else{"media"}), name: std::path::Path::new(path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default(),
            kind: if pic { CKind::Picture } else { CKind::Sound }, path: Some(path.to_string()), channel: None, channels: if pic { 0 } else { 2 }, file_channels: if pic { 0 } else { 2 },
            width: a.width, height: a.height, frame_rate: FrameRate::from_f64(if a.fps > 0.0 { a.fps } else { p.fps.max(1.0) }), sample_rate: 48_000, bits: 16,
            length: if crate::render::is_still_path(path) && pic { Tick::ZERO } else { tk(a.duration) }, offset: Tick::ZERO, start_tc: None, tc_rate: rate, embedded: None, markers: vec![], nested: None }); doc.sources.len() - 1 })
    };
    // kimo keeps a dissolve as an overlap (outgoing clip runs past the cut on its track, incoming clip on a track above);
    // AAF keeps both on one track with the outgoing segment overlapping the transition. Put the incoming clip on the
    // outgoing clip's track: the outgoing length already includes the overlap.
    let tol = 0.5 / p.fps.max(1.0); let mut home: HashMap<&str, usize> = HashMap::new();
    for (ti, tr) in p.tracks.iter().enumerate() { for c in tr.clips.iter() {
        let Some(t) = c.transition_in.as_ref().filter(|t| ["crossfade", "dissolve", "dip_black", "dip_white"].contains(&t.kind.as_str())) else { continue };
        if let Some(oi) = p.tracks[..ti].iter().enumerate().rev().find_map(|(oi, ot)| ot.clips.iter().any(|o| o.start < c.start - tol && (o.start + o.duration - (c.start + t.duration)).abs() < tol).then_some(oi)) { home.insert(c.id.as_str(), oi); }
    } }
    let (mut vn, mut an) = (0u32, 0u32); let mut comp = Composition { name: if p.name.is_empty() { "kimo".into() } else { p.name.clone() }, aaf_mob_id: None, rate, sample_rate: 48_000, width: p.width, height: p.height, start_tc: 0, drop: false, tracks: vec![], markers: vec![] };
    for ti in 0..p.tracks.len() {
        let mut clips: Vec<&crate::model::Clip> = p.tracks.iter().enumerate().flat_map(|(si, st)| st.clips.iter().map(move |c| (si, &**c))).filter(|(si, c)| home.get(c.id.as_str()).copied().unwrap_or(*si) == ti).map(|(_, c)| c).collect();
        clips.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        let mut pic = CTrack { kind: CKind::Picture, name: p.tracks[ti].name.clone(), number: 0, channels: 0, items: vec![] }; let mut snd = CTrack { kind: CKind::Sound, name: p.tracks[ti].name.clone(), number: 0, channels: 2, items: vec![] };
        let (mut tp, mut ts) = (0.0f64, 0.0f64);
        for c in clips {
            let KSource::Media { asset } = &c.source else { out.push(format!("\"{}\" is not media; AAF and OMF carry media clips only", c.name.clone().unwrap_or_else(|| c.id.clone()))); continue };
            let Some(a) = p.assets.get(asset) else { continue }; let path = p.resolve(&a.path); let audio_only = c.props.get("audio_only").map_or(false, |q| q.base >= 0.5) || a.width == 0;
            let name = c.name.clone().unwrap_or_else(|| c.id.clone()); let vol = c.audio.volume.base;
            let tr_in = c.transition_in.as_ref().filter(|t| home.contains_key(c.id.as_str()) || ["crossfade", "dissolve", "dip_black", "dip_white"].contains(&t.kind.as_str())).filter(|t| t.duration > 0.0);
            let mut place = |trk: &mut CTrack, cursor: &mut f64, s: usize, kind_pic: bool| {
                let mut start = c.start;
                if let Some(t) = tr_in.filter(|_| *cursor > c.start + tol) { // overlaps the previous segment by the transition
                    let d = t.duration; trk.items.push(CItem::Transition(CTransition { len: tk(d), cut: Tick::ZERO, effect: if kind_pic { if t.kind == "dip_black" { "dip_to_black".into() } else { "cross_dissolve".into() } } else { "constant_power".into() } }));
                    start = c.start; *cursor = c.start; }
                else if start > *cursor + tol { trk.items.push(CItem::Filler(tk(start - *cursor))); *cursor = start; }
                trk.items.push(CItem::Clip(CClip { len: tk(c.duration), source: s, start: tk(c.in_point), gain: (!kind_pic && (vol - 1.0).abs() > 1e-6).then(|| Gain::Constant(vol)), name: name.clone() }));
                *cursor = start + c.duration;
            };
            if !audio_only { let s = source(&mut doc, &path, a, true, false); place(&mut pic, &mut tp, s, true); }
            if routes.heard.contains(&c.id) { let s = source(&mut doc, &path, a, false, audio_only); place(&mut snd, &mut ts, s, false); }
            if (c.speed - 1.0).abs() > 1e-6 { out.push(format!("\"{name}\": speed {} is written at normal speed (AAF motion effects are not written)", c.speed)); }
        }
        if !pic.items.is_empty() { vn += 1; pic.number = vn; comp.tracks.push(pic); }
        if !snd.items.is_empty() { an += 1; snd.number = an; comp.tracks.push(snd); }
    }
    for m in &p.markers { comp.markers.push(CMarker { start: tk(m.time), duration: tk(m.duration), name: m.name.clone(), comment: String::new(), color: None }); }
    doc.compositions.push(comp); doc
}

fn export_aaf(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let path = str_arg(a, "path")?.to_string(); let lower = path.to_lowercase();
    let fmt = a.get("format").and_then(|v| v.as_str()).map(String::from).unwrap_or_else(|| if lower.ends_with(".omf") { "omf".into() } else { "aaf".into() });
    if let Some(v)=a.get("embedded_handles") {
        if a.get("audio_post").and_then(Value::as_bool)!=Some(true) || fmt!="aaf" {
            return Err("embedded_handles requires audio_post:true and AAF format".into());
        }
        if a.get("overwrite").is_some_and(|v|v.as_bool()!=Some(false)) {
            return Err("embedded sound-post AAF is create-only; overwrite must be false or omitted".into());
        }
        let n=v.as_u64().filter(|n|*n<=384000).ok_or("embedded_handles must be 0..384000 native sample frames on each side")?;
        return audio_post::export_embedded(ss,&path,n as i64);
    }
    if let Some(v)=a.get("audio_post") { if v.as_bool().ok_or("audio_post must be a boolean")? {
        if fmt!="aaf" {return Err("audio_post requires AAF, not OMF".into());}
        return audio_post::export(ss,&path,a.get("overwrite").and_then(|v|v.as_bool()).unwrap_or(false));
    }}
    if std::path::Path::new(&path).exists() && !a.get("overwrite").and_then(|v| v.as_bool()).unwrap_or(false) { return Err(format!("{path} exists; pass overwrite: true to replace it")); }
    let mut out = vec![];
    let mut audio_losses = crate::audio::crossfade::legacy_interchange_audio_losses(&ss.project, &mut out)?;
    let routes = legacy_audio_routes(&ss.project, &mut out, &mut audio_losses)?;
    let mut doc = to_doc(&ss.project, &routes, &mut out);
    if fmt == "omf" { let n = doc.compositions[0].tracks.len(); doc.compositions[0].tracks.retain(|t| t.kind == CKind::Sound); if doc.compositions[0].tracks.len() < n { out.push("OMF carries sound only: the picture tracks are not written".into()); } }
    if doc.compositions[0].tracks.is_empty() { return Err("no media clips to export".into()); }
    let mut rep = Report::default();
    let bytes = match fmt.as_str() { "aaf" => craft_aaf::aaf::write(&doc, &craft_aaf::aaf::WriteOptions { identity: ID, small_sectors: false }, &mut rep), "omf" => craft_aaf::omf::write(&doc, &ID, &mut rep), o => return Err(format!("format must be aaf or omf, got '{o}'")) }.map_err(|e| format!("{fmt} export failed: {e}"))?;
    notes(&rep, &mut out);
    std::fs::write(&path, &bytes).map_err(|e| format!("could not write {path}: {e}"))?;
    let c = &doc.compositions[0];
    Ok(json!({"path": path, "format": fmt, "bytes": bytes.len(), "picture_tracks": c.tracks.iter().filter(|t| t.kind == CKind::Picture).count(), "sound_tracks": c.tracks.iter().filter(|t| t.kind == CKind::Sound).count(), "sources": doc.sources.len(), "notes": out, "audio_losses": audio_losses}))
}

/// One shared exact edit-unit placement pass for both track kinds. Retain
/// the legacy dissolve overlap conversion, but never use a floating 20ms
/// "near the picture" heuristic to identify independent sound.
type Placed<'a> = (Tick, Tick, &'a CClip, Option<(Tick,String)>);
fn place_segments(t: &CTrack) -> Vec<Placed<'_>> {
    let mut placed: Vec<Placed<'_>> = Vec::new();
    let mut cur=Tick::ZERO;
    let mut pending=None;
    for it in &t.items {
        match it {
            CItem::Filler(l)=>cur=cur+*l,
            CItem::Transition(tr)=>{
                if let Some(last)=placed.last_mut(){if last.1>tr.len{last.1=last.1-tr.len;}}
                cur=cur-tr.len;
                pending=Some((tr.len,tr.effect.clone()));
            }
            CItem::Clip(c)=>{placed.push((cur,c.len,c,pending.take()));cur=cur+c.len;}
        }
    }
    placed
}
type SoundKey=(String,String,Tick,Tick,Tick);
fn sound_key(doc:&Document,start:Tick,len:Tick,c:&CClip)->Option<SoundKey>{
    let s=doc.sources.get(c.source)?;
    let path=s.path.as_ref()?;
    if s.channel.is_some(){return None;}
    Some((s.key.clone(),path.clone(),start,len,c.start-s.offset))
}

fn import_aaf(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let path = str_arg(a, "path")?.to_string();
    if let Some(v)=a.get("audio_post") {if v.as_bool().ok_or("audio_post must be a boolean")? {return audio_post::import(ss,&path,a);}}
    let bytes = std::fs::read(&path).map_err(|e| format!("could not read {path}: {e}"))?;
    let mut rep = Report::default(); let omf = path.to_lowercase().ends_with(".omf") || bytes.starts_with(b"\xa4\x43\x4d\xa5") || !bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]);
    let doc = if omf { craft_aaf::omf::read(&bytes, &mut rep) } else { craft_aaf::aaf::read(&bytes, &mut rep) }.map_err(|e| format!("could not read the {} file: {e}", if omf { "OMF" } else { "AAF" }))?;
    let mut out = vec![]; notes(&rep, &mut out);
    let comp = doc.compositions.first().ok_or("the document has no composition")?; let offset = opt_num(a, "start", 0.0); let base = std::path::Path::new(&path).parent().map(|d| d.to_path_buf());
    let mut assets: HashMap<usize, Option<String>> = HashMap::new();
    let placed:Vec<_>=comp.tracks.iter().map(place_segments).collect();
    // A sound item is consumed at most once, even if several pictures
    // reference identical source media. Refuse ambiguity and channel folds.
    let mut sound:HashMap<SoundKey,Vec<(usize,usize)>>=HashMap::new();
    for (ti,t) in comp.tracks.iter().enumerate().filter(|(_,t)|t.kind==CKind::Sound){
        let _=t;
        for (si,(start,len,c,_)) in placed[ti].iter().enumerate(){
            if doc.sources.get(c.source).is_some_and(|s|s.channel.is_some()){
                return Err(format!("audio '{}' selects a source channel; use audio_post:true or printed stems for exact channel routing",c.name));
            }
            if let Some(k)=sound_key(&doc,*start,*len,c){sound.entry(k).or_default().push((ti,si));}
        }
    }
    let mut collapsed=HashSet::new();
    let (mut tracks, mut n) = (vec![], 0usize);
    let mut asset_of = |ss: &mut Session, i: usize, out: &mut Vec<String>| -> Option<String> {
        assets.entry(i).or_insert_with(|| { let s = doc.sources.get(i)?; if s.nested.is_some() { out.push(format!("nested sequence \"{}\" is not imported", s.name)); return None; }
            let Some(p) = s.path.clone() else { out.push(format!("\"{}\": embedded media is not imported", s.name)); return None };
            let p = if std::path::Path::new(&p).exists() { p } else { base.as_ref().map(|b| b.join(&p).to_string_lossy().to_string()).filter(|q| std::path::Path::new(q).exists()).unwrap_or(p) };
            match crate::commands::dispatch_nested(ss, "import_media", &json!({"path": p})) { Ok(r) => r["asset_id"].as_str().map(String::from), Err(e) => { out.push(format!("media {p} is offline ({e}); its clips are skipped")); None } } }).clone()
    };
    for kind in [CKind::Picture, CKind::Sound] { for (ti,t) in comp.tracks.iter().enumerate().filter(|(_,t)| t.kind == kind) {
        let mut tid: Option<String> = None; let mut made: Vec<(String, Option<(f64, String)>)> = vec![];
        for (si,(start,len,c,tr)) in placed[ti].iter().enumerate() {
            let s = doc.sources.get(c.source);
            if kind == CKind::Sound && collapsed.contains(&(ti,si)) { continue; }
            let Some(asset) = asset_of(ss, c.source, &mut out) else { continue };
            if tid.is_none() { tid = crate::commands::dispatch_nested(ss, "add_track", &json!({"name": t.name}))?["track_id"].as_str().map(String::from); tracks.extend(tid.clone()); }
            let src_in = secs(c.start - s.map_or(Tick::ZERO, |s| s.offset)).max(0.0);
            let r=if kind==CKind::Picture{
                let r=crate::commands::dispatch_nested(ss,"add_clip",&json!({"track_id":tid,"source_type":"media","asset_id":asset,"start":secs(*start)+offset,"duration":secs(*len),"in_point":src_in}))?;
                let candidate=sound_key(&doc,*start,*len,c).and_then(|k|sound.get(&k))
                    .filter(|v|v.len()==1).map(|v|v[0]).filter(|v|!collapsed.contains(v));
                let (mute,vol)=if let Some((ati,asi))=candidate{
                    collapsed.insert((ati,asi));
                    let snd=placed[ati][asi].2;
                    if matches!(snd.gain,Some(Gain::Varying{..})){out.push(format!("audio '{}': gain automation not carried",snd.name));}
                    (false,match &snd.gain{Some(Gain::Constant(g))=>*g,_=>1.0})
                }else{(true,1.0)};
                crate::commands::dispatch_nested(ss,"set_audio",&json!({"clip_id":r["clip_id"],"mute":mute,"volume":vol}))?;
                r
            }else{
                let vol=match &c.gain{Some(Gain::Constant(g))=>*g,_=>1.0};
                crate::commands::dispatch_nested(ss,"add_audio_clip",&json!({"asset_id":asset,"track_id":tid,"start":secs(*start)+offset,"duration":secs(*len),"in_point":src_in,"volume":vol}))?
            };
            if matches!(c.gain, Some(Gain::Varying { .. })) { out.push(format!("audio '{}': gain automation not carried",c.name)); }
            n+=1; made.push((r["clip_id"].as_str().unwrap_or_default().to_string(),tr.as_ref().map(|(d,k)|(secs(*d),k.clone()))));
        }
        for (cid, tr) in made { if let Some((d, eff)) = tr { if kind == CKind::Picture { let k = if eff.contains("black") { "dip_black" } else { "crossfade" }; let _ = crate::commands::dispatch_nested(ss, "add_transition", &json!({"clip_id": cid, "kind": k, "duration": d})); } } }
    } }
    for m in &comp.markers { let _ = crate::commands::dispatch_nested(ss, "add_marker", &json!({"time": secs(m.start) + offset, "name": if m.name.is_empty() { &m.comment } else { &m.name }, "duration": secs(m.duration)})); }
    Ok(json!({"format": if omf { "omf" } else { "aaf" }, "composition": comp.name, "tracks": tracks, "clips": n, "markers": comp.markers.len(), "notes": out}))
}

pub fn commands() -> Vec<Command> { vec![
    Command { name: "export_aaf", description: "Export the edit as AAF (Edit Protocol: Avid Media Composer, Pro Tools, Premiere, Resolve) or OMF 2.0 (sound only, for audio post). Media clips with in points, linked sound, clip gain, dissolves and markers; media referenced by path. Format from the extension (.aaf/.omf) unless given. audio_post:true writes a strictly validated 48 kHz sound-only linked PCM WAV AAF with native rates, J/L spans, independent overlap lanes and linear/hold gain; refuses unsupported processing. Optional embedded_handles prints pinned exact PCM essence and requested symmetric native sample handles into one new AAF, without external locators.", mutates: false,
        schema: obj(vec![("path", s(".aaf or .omf file")), ("format", json!({"type":"string","enum":["aaf","omf"]})), ("overwrite", json!({"type":"boolean"})), ("audio_post", json!({"type":"boolean","description":"strict linked PCM WAV sound edit handoff, AAF only"})), ("embedded_handles", json!({"type":"integer","minimum":0,"maximum":384000,"description":"With audio_post:true, create-only AAF: exact embedded PCM essence with this many additional native sample frames on both sides of every edit. Require full reviewed original pins and every requested handle; no clipping or replacement."}))], &["path"]),
        run: export_aaf },
    Command { name: "import_aaf", description: "Import an AAF or OMF document's first composition onto new kimo tracks. Imports picture clips (with their linked sound), unlinked sound on audio tracks with clip gain, dissolves, markers. Media found by path (or next to the document); embedded media, nested sequences and effects are listed in notes. audio_post:true strictly restores linked PCM sound edits and gain automation without guessing picture/audio linkage.", mutates: true,
        schema: obj(vec![("path", s(".aaf or .omf file")), ("start", n("timeline seconds to place it at, default 0")), ("audio_post", json!({"type":"boolean","description":"strict 48 kHz linked PCM sound AAF import; reject unsupported data"}))], &["path"]),
        run: import_aaf },
    audio_ingest::command(),
    verified_external_edit::inspect_command(),
    verified_external_edit::command(),
    verified_external_edit::return_command(),
] }
