//! Read-only source-clock monitor for a conventional trim/slip edit. It reports
//! native decoded picture references, *not* a second implementation of Kimo's
//! export conform filter or a promise that the proposed edit is legal.
use super::kit::*;
use crate::model::{Clip, Project, Source, TimeMode};
use std::{collections::{BTreeMap, BTreeSet}, path::{Path, PathBuf}, process::Command as Process, time::{Duration, Instant}};

const MAX_FRAMES: usize = 216_000;
const FRAME_EPS: f64 = 1e-6;
const MAX_TICK_UNCERTAINTY: f64 = 1. / 1024.;

fn tick_uncertainty(ticks: f64) -> f64 {
    8. * f64::EPSILON * ticks.abs().max(1.)
}


#[derive(Debug)]
struct PictureClock {
    ticks: Vec<i64>,
    end: i64, // exclusive end in the media time base
    num: u32,
    den: u32,
}
fn integer(v: &Value) -> Option<i64> { v.as_i64().or_else(|| v.as_str()?.parse().ok()) }

impl PictureClock {
    fn parse(v: &Value) -> Result<Self, String> {
        let s = v["streams"].as_array().and_then(|s| s.first()).ok_or("no original video stream")?;
        let (num, den): (u32, u32) = s["time_base"].as_str().and_then(|x| x.split_once('/'))
            .and_then(|(a,b)| Some((a.parse().ok()?, b.parse().ok()?)))
            .filter(|&(a,b)| a > 0 && b > 0).ok_or("invalid video time base")?;
        let origin = v["format"]["start_time"].as_str().and_then(|x| x.parse::<f64>().ok());
        if origin != Some(0.0) || integer(&s["start_pts"]) != Some(0) {
            return Err("unsupported: monitor requires zero media and video start timestamps".into());
        }
        if s["disposition"]["attached_pic"].as_u64().unwrap_or(0) != 0 {
            return Err("unsupported: attached cover art is not timed picture".into());
        }
        let frames = v["frames"].as_array().ok_or("decoded frame timestamps absent")?;
        if frames.is_empty() || frames.len() > MAX_FRAMES {
            return Err(format!("monitor requires 1..={MAX_FRAMES} decoded frames"));
        }
        let mut ticks = Vec::with_capacity(frames.len());
        for f in frames {
            crate::guard::check();
            let pts = integer(&f["best_effort_timestamp"]).ok_or("decoded picture missing a presentation timestamp")?;
            if ticks.last().map_or(pts != 0, |x| pts <= *x) {
                return Err("unsupported: presentation timestamps are not strictly increasing from zero".into());
            }
            ticks.push(pts);
        }
        let last = *ticks.last().unwrap();
        let duration = integer(&frames.last().unwrap()["duration"]).filter(|n| *n > 0)
            .or_else(|| integer(&frames.last().unwrap()["pkt_duration"]).filter(|n| *n > 0));
        let frame_end = duration.and_then(|d| last.checked_add(d));
        let stream_end = integer(&s["duration_ts"]).filter(|n| *n > last);
        // Last-frame coverage cannot be inferred from average frame rate.
        let end = match (frame_end, stream_end) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) | (None, Some(a)) => a,
            _ => return Err("unknown last frame end: cannot measure right handle".into()),
        };
        if end <= last || tick_uncertainty(end as f64) > MAX_TICK_UNCERTAINTY {
            return Err("unsupported source clock extent".into());
        }
        Ok(Self { ticks, end, num, den })
    }
    fn seconds(&self, t: i64) -> f64 { t as f64 * self.num as f64 / self.den as f64 }
    fn tick_at(&self, seconds: f64) -> f64 {
        let q = seconds * self.den as f64 / self.num as f64;
        // Absorb unavoidable sub-tick floating conversion noise, never round
        // a genuine fractional tick to a neighboring media frame.
        let nearest = q.round();
        if (q-nearest).abs() <= tick_uncertainty(q).min(MAX_TICK_UNCERTAINTY) { nearest } else { q }
    }
    fn duration(&self) -> f64 { self.seconds(self.end) }
    fn at(&self, seconds: f64) -> Option<usize> {
        let t = self.tick_at(seconds);
        if !t.is_finite() || t < 0. || t >= self.end as f64 { return None; }
        self.ticks.partition_point(|&p| p as f64 <= t).checked_sub(1)
    }
    fn reference(&self, seconds: f64) -> Result<Value, String> {
        let i = self.at(seconds).ok_or("source frame outside half-open picture extent")?;
        let (pts, end) = (self.ticks[i], self.ticks.get(i+1).copied().unwrap_or(self.end));
        Ok(json!({"ordinal":i, "pts":pts,"interval_end_pts":end,
            "time_base":{"num":self.num,"den":self.den},"pts_seconds":self.seconds(pts),
            "interval_end_seconds":self.seconds(end),"requested_seconds":seconds}))
    }
    fn handles(&self, a: f64, b: f64, fps: f64) -> Result<Value, String> {
        if !a.is_finite() || !b.is_finite() || a < 0. || b <= a || b > self.duration() + 1e-8 {
            return Err("source range outside original picture extent".into());
        }
        let left = a;
        let right = (self.duration()-b).max(0.);
        let lt = self.tick_at(a); let rt = self.tick_at(b);
        // Completely unused picture intervals; a partly intersecting native
        // frame is deliberately not counted as a whole spare source frame.
        let whole_left = self.ticks[1..].partition_point(|&p| p as f64 <= lt);
        let whole_right = self.ticks.len()-self.ticks.partition_point(|&p| (p as f64) < rt);
        let in_project_frames = |seconds: f64| (seconds*fps+FRAME_EPS).floor() as u64;
        Ok(json!({"left_seconds":left,"right_seconds":right,
            "left_project_frames":in_project_frames(left),"right_project_frames":in_project_frames(right),
            "left_whole_source_frames":whole_left,"right_whole_source_frames":whole_right,
            "picture_extent_seconds":self.duration(),"picture_end_pts":self.end,
            "bounds_only":true}))
    }
}

fn remaining(deadline: Instant) -> Result<Duration,String> {
    let rem = deadline.saturating_duration_since(Instant::now());
    if rem.is_zero() { return Err("trim monitor deadline exceeded".into()); } Ok(rem)
}
struct SourceEvidence { clock: PictureClock, stamp: crate::proxy::Stamp }
impl std::ops::Deref for SourceEvidence {
    type Target=PictureClock;
    fn deref(&self)->&PictureClock { &self.clock }
}
fn read_clock(path: &Path, deadline: Instant) -> Result<SourceEvidence, String> {
    let stamp=crate::proxy::stamp(path)?;
    // Decoded frames (not packet counts) give presentation order with B
    // pictures and distinguish native source frames from nominal fps.
    let mut cmd = Process::new("ffprobe");
    cmd.args(["-v","error","-select_streams","v:0","-threads","2","-show_entries",
        "format=start_time:stream=time_base,start_pts,duration_ts:stream_disposition=attached_pic:frame=best_effort_timestamp,duration,pkt_duration",
        "-of","json"]).arg(path);
    let bytes = crate::color::process::decode_capture(&mut cmd,32<<20,remaining(deadline)?)?;
    let v = serde_json::from_slice(&bytes).map_err(|e| format!("invalid frame clock: {e}"))?;
    let clock=PictureClock::parse(&v)?;
    if crate::proxy::stamp(path)? != stamp { return Err("source changed while indexing pictures".into()); }
    Ok(SourceEvidence {clock,stamp})
}

#[derive(Clone)]
struct Range {
    clip_id: String, asset_id: String, path: PathBuf, source_in: f64, source_out: f64,
    start_frame: i64, frames: i64,
}
fn picture_range(p: &Project, clip: &Clip, fps: f64, slip_frames: i64) -> Result<Range,String> {
    let Source::Media { asset } = &clip.source else { return Err("not a timed media clip".into()); };
    if clip.speed != 1. || clip.retimed() || !matches!(clip.time_mode,TimeMode::Normal) || clip.posterize_fps > 0. {
        return Err("unsupported: speed/retime/reverse/freeze/posterize changes the picture clock".into());
    }
    let frame = |t: f64| -> Result<i64,String> {
        let n = t*fps;
        if !n.is_finite() || n < 0. || n > f64::from(i32::MAX) || (n-n.round()).abs() > FRAME_EPS {
            return Err("unsupported: monitor needs frame-aligned clip start and duration".into());
        }
        Ok(n.round() as i64)
    };
    let start_frame = frame(clip.start)?;
    let frames = frame(clip.duration)?;
    if frames <= 0 { return Err("clip has no project frames".into()); }
    let a = p.assets.get(asset).ok_or("missing asset record")?;
    let path = PathBuf::from(p.resolve(&a.path));
    if a.width == 0 || a.height == 0 || crate::render::is_still_path(&path.to_string_lossy())
        || path.extension().is_some_and(|e|e.eq_ignore_ascii_case("kimopx")) ||
        clip.props.get("audio_only").is_some_and(|x|x.at(0.)>=0.5) {
        return Err("unsupported: source has no timed picture".into());
    }
    if !path.is_file() { return Err("original source not available as a local file".into()); }
    let source_in = clip.in_point + slip_frames as f64/fps;
    let source_out = source_in + frames as f64/fps;
    Ok(Range { clip_id:clip.id.clone(),asset_id:asset.clone(),path,source_in,source_out,start_frame,frames })
}

// A gap/ambiguity is explicit. Never select an unrelated clip merely because
// its start happened to be closest.
fn neighbor<'a>(selected: &Clip, peers: impl Iterator<Item=&'a Clip>, before: bool, fps: f64) -> Result<Option<&'a Clip>,String> {
    let cut = if before { selected.start } else { selected.start+selected.duration };
    let eps = FRAME_EPS/fps;
    let mut chosen = None;
    for c in peers.filter(|c|c.id!=selected.id) {
        let (a,b)=(c.start,c.start+c.duration);
        if a < cut-eps && b > cut+eps {
            return Err("ambiguous overlapping clip at edit point".into());
        }
        let abuts = if before { (b-cut).abs() <= eps && a < cut-eps } else { (a-cut).abs()<=eps && b>cut+eps };
        if abuts {
            if chosen.is_some() { return Err("multiple clips abut edit point".into()); }
            chosen=Some(c);
        }
    }
    Ok(chosen)
}

struct Slot { value: Value, picture: Option<(PathBuf,usize)> }
impl Slot {
    fn unavailable(name: &str, status: &str, reason: &str) -> Self {
        Self { value:json!({"slot":name,"status":status,"reason":reason}), picture:None }
    }
    fn ready(name:&str, r:&Range, clock:&PictureClock, fps:f64, last:bool) -> Result<Self,String>{
        let off=if last { r.frames-1 } else { 0 };
        let t=r.source_in+off as f64/fps;
        let reference=clock.reference(t)?;
        let ordinal=reference["ordinal"].as_u64().unwrap() as usize;
        let handles=clock.handles(r.source_in,r.source_out,fps)?;
        Ok(Self { value:json!({"slot":name,"status":"ready","clip_id":r.clip_id,"asset_id":r.asset_id,
            "timeline_frame":r.start_frame+off,"timeline_seconds":(r.start_frame+off)as f64/fps,
            "source_in":r.source_in,"source_out_exclusive":r.source_out,
            "source_frame":reference,"handles":handles}),picture:Some((r.path.clone(),ordinal)) })
    }
}

fn read_range(p:&Project, clip:&Clip, fps:f64, slip:i64, clocks:&mut BTreeMap<PathBuf,Result<SourceEvidence,String>>,
              verified:&mut BTreeSet<String>,deadline:Instant) -> Result<Range,String> {
    let r=picture_range(p,clip,fps,slip)?;
    // Clock reuse by path must never bypass a distinct asset ID's pin.
    // Each actual selected or adjacent supported source is verified once.
    if !verified.contains(&r.asset_id){crate::media_pins::verify_asset(p,&r.asset_id)?;verified.insert(r.asset_id.clone());}
    if !clocks.contains_key(&r.path) {
        let clock = read_clock(&r.path,deadline);
        clocks.insert(r.path.clone(),clock);
    }
    Ok(r)
}

fn sheet(slots:&mut [Slot], clocks:&BTreeMap<PathBuf,Result<SourceEvidence,String>>, path:&str, tile:usize, deadline:Instant) -> Result<(usize,usize),String> {
    let target = Path::new(path);
    if !target.extension().is_some_and(|x|x.eq_ignore_ascii_case("png")) { return Err("trim monitor path must end in .png".into()); }
    if target.exists() { return Err("trim monitor image already exists; choose a new path".into()); }
    let mut by_path: BTreeMap<PathBuf,BTreeSet<usize>>=BTreeMap::new();
    for (p,k) in slots.iter().filter_map(|s| s.picture.as_ref()) {
        by_path.entry(p.clone()).or_default().insert(*k);
    }
    let mut pictures = BTreeMap::new();
    let frame_len=tile*tile*4;
    for (p, indices) in by_path {
        // One decode per original, stop after the last requested ordinal;
        // select before resize or RGB conversion, never timestamp-seek to
        // an adjacent keyframe and call it the requested native picture.
        let select=indices.iter().map(|i|format!("eq(n\\,{i})")).collect::<Vec<_>>().join("+");
        // Fit the display aspect ratio (including SAR), not the
        // encoded width/height. FFmpeg's input autorotation is retained.
        // This is still an unmanaged raw-source thumbnail, not a grade.
        let vf=format!("select={select},scale=w='if(gte(dar,1),{tile},max(1,round({tile}*dar)))':h='if(gte(dar,1),max(1,round({tile}/dar)),{tile})',setsar=1,pad={tile}:{tile}:(ow-iw)/2:(oh-ih)/2,format=rgba");
        let mut cmd=Process::new("ffmpeg");
        cmd.args(["-v","error","-nostdin","-threads","2","-i"]).arg(&p)
            .args(["-map","0:v:0","-an","-sn","-dn","-filter_threads","1","-vf",&vf,
                   "-frames:v",&indices.len().to_string(),"-fps_mode","passthrough",
                   "-c:v","rawvideo","-threads","1","-f","rawvideo","-"]);
        let stamp=&clocks.get(&p).ok_or("missing picture clock")?.as_ref().map_err(Clone::clone)?.stamp;
        if crate::proxy::stamp(&p)?!=*stamp { return Err("source changed after picture indexing".into()); }
        let want=indices.len()*frame_len;
        let raw=crate::color::process::decode_capture(&mut cmd,want,remaining(deadline)?)?;
        if crate::proxy::stamp(&p)?!=*stamp { return Err("source changed while decoding pictures".into()); }
        if raw.len()!=want { return Err("source monitor did not decode every requested picture".into()); }
        for (i,rgba) in indices.into_iter().zip(raw.chunks_exact(frame_len)) {
            pictures.insert((p.clone(),i),rgba.to_vec());
        }
    }
    let (w,h)=(tile*4,tile);
    let mut image=crate::effects::Frame::new(w,h);
    for (i,s) in slots.iter_mut().enumerate() {
        let x=i*tile;
        s.value["image_region"]=json!({"x":x,"y":0,"width":tile,"height":tile});
        for row in 0..tile { for col in 0..tile {
            let o=(row*w+x+col)*4;
            if let Some(rgba)=s.picture.as_ref().and_then(|k|pictures.get(k)) {
                let k=(row*tile+col)*4;
                for ch in 0..4 { image.d[o+ch]=rgba[k+ch] as f32/255.; }
            } else {
                image.d[o]=0.1; image.d[o+1]=0.1; image.d[o+2]=0.1; image.d[o+3]=1.;
            }
        }}
    }
    // Stage a fresh PNG and publish without clobbering any existing path,
    // including one created by another request during the decode.
    use std::sync::atomic::{AtomicU64,Ordering};
    static NEXT:AtomicU64=AtomicU64::new(0);
    let parent=target.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let temporary=parent.join(format!(".kimo-trim-monitor-{}-{}.png",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
    std::fs::OpenOptions::new().write(true).create_new(true).open(&temporary).map_err(|e|e.to_string())?;
    struct Stage(PathBuf);
    impl Drop for Stage { fn drop(&mut self){let _=std::fs::remove_file(&self.0);} }
    let staged=Stage(temporary);
    crate::render::write_image(&image,staged.0.to_str().ok_or("non-Unicode image path")?)?;
    std::fs::hard_link(&staged.0,target).map_err(|e|format!("cannot publish source sheet without overwrite: {e}"))?;
    Ok((w,h))
}

fn run(ss:&mut Session,a:&Value)->Result<Value,String>{
    let id=str_arg(a,"clip_id")?;
    let p=&ss.project;
    let fps=p.fps;
    if !fps.is_finite() || fps<=0. { return Err("invalid project fps".into()); }
    let slip=match a.get("slip_frames") {
        None=>0, Some(v)=>v.as_i64().filter(|x|(-1_000_000..=1_000_000).contains(x)).ok_or("slip_frames must be an integer in -1000000..1000000")?
    };
    let tile=match a.get("tile_px") {
        None=>192, Some(v)=>v.as_u64().filter(|x|(64..=320).contains(x)).ok_or("tile_px must be an integer in 64..320")? as usize
    };
    let path=match a.get("path") { None=>None,Some(v)=>Some(v.as_str().ok_or("path must be a string")?) };
    let deadline=Instant::now()+Duration::from_secs(90);
    let (track,clip)=p.tracks.iter().find_map(|t|t.clips.iter().find(|c|c.id==id).map(|c|(t,c.as_ref())))
        .ok_or("trim monitor needs a top-level clip ID")?;
    let mut warnings=vec!["Picture handles are not permission to edit: check track locks, other linked media, audio and transitions."];
    if track.locked { warnings.push("Selected track is locked."); }
    if clip.transition_in.is_some() || clip.audio.lead!=0. || clip.audio.tail!=0. {
        warnings.push("Incoming transition or J/L audio is present; references show raw source only.");
    }
    let mut clocks=BTreeMap::new();let mut verified=BTreeSet::new();
    let original=read_range(p,clip,fps,0,&mut clocks,&mut verified,deadline)?;
    let clock=clocks[&original.path].as_ref().map_err(Clone::clone)?;
    let original_handles=clock.handles(original.source_in,original.source_out,fps)?;
    let r=picture_range(p,clip,fps,slip)?;
    // A proposed slip outside available picture remains inspectable with
    // explicit unavailable source panels and the *current* handle limits.
    let proposed=clock.handles(r.source_in,r.source_out,fps);
    let (first,last)=if let Err(e)=&proposed {
        (Slot::unavailable("selected_in","outside_picture",e),Slot::unavailable("selected_out","outside_picture",e))
    } else { (Slot::ready("selected_in",&r,clock,fps,false)?,Slot::ready("selected_out",&r,clock,fps,true)?) };
    let mut adjacent = |before:bool, name:&str| -> Slot {
        let c=match neighbor(clip,track.clips.iter().map(|c|c.as_ref()),before,fps) {
            Err(e)=>return Slot::unavailable(name,"ambiguous",&e),
            Ok(None)=>return Slot::unavailable(name,"gap_or_track_edge","no abutting clip"),
            Ok(Some(c))=>c,
        };
        if c.transition_in.is_some() || c.audio.lead!=0. || c.audio.tail!=0. {
            warnings.push("Adjacent clip has transition or split audio; source picture only.");
        }
        let result=read_range(p,c,fps,0,&mut clocks,&mut verified,deadline).and_then(|r| {
            let clock=clocks[&r.path].as_ref().map_err(Clone::clone)?;
            Slot::ready(name,&r,clock,fps,before)
        });
        result.unwrap_or_else(|e| {
            let mut slot=Slot::unavailable(name,"unsupported",&e);
            slot.value["clip_id"]=json!(c.id); slot
        })
    };
    let mut slots=[adjacent(true,"previous_out"),first,last,adjacent(false,"next_in")];
    for (p,evidence) in &clocks {
        if let Ok(evidence)=evidence {
            if crate::proxy::stamp(p)?!=evidence.stamp { return Err("source changed while preparing monitor".into()); }
        }
    }
    let image=if let Some(path)=path {
        let (w,h)=sheet(&mut slots,&clocks,path,tile,deadline)?;
        ss.media.push(crate::commands::Media {path:path.to_string(),w:w as u32,h:h as u32,mime:"image/png"});
        json!({"path":path,"width":w,"height":h,"pixel_domain":"unmanaged raw native-picture thumbnails, not effects/color-managed output"})
    } else { Value::Null };
    Ok(json!({"clip_id":id,"track_id":track.id,"slip_frames":slip,"fps":fps,
        "native_reference_rule":"original decoded picture whose presentation interval contains the requested source time",
        "conformed_export_frame":false,"edit_validated":false,"original_handles":original_handles,
        "proposed":{"source_in":r.source_in,"source_out_exclusive":r.source_out,
                    "within_picture_extent":proposed.is_ok(),"handles":proposed.ok()},
        "slots":slots.map(|s|s.value),"warnings":warnings,"image":image}))
}

pub fn commands()->Vec<Command>{vec![Command{
    name:"trim_monitor", mutates:false,description:"Read-only four-up source trim/slip monitor: previous outgoing picture, selected source in, selected last project-frame sample, next incoming picture. Reports original decoded frame ordinal, rational presentation ticks, VFR intervals and picture-only handles. Optional signed slip_frames previews a source offset without editing; path writes a raw native source PNG sheet. Supports frame-aligned, unretimed 1x forward local media with zero start timestamps. References are native source pictures, not composited/effects/conformed export; not a legal-edit or audio validation.",
    schema:obj(vec![("clip_id",s("top-level clip ID")),("slip_frames",json!({"type":"integer","minimum":-1000000,"maximum":1000000})),
        ("path",s("optional new PNG path for the source picture sheet")),("tile_px",json!({"type":"integer","minimum":64,"maximum":320}))],&["clip_id"]),
    run,
}]}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_camera_clocks_snap_only_tick_roundoff() {
        let exact=737_352_000;
        let clock=PictureClock{ticks:vec![0,exact-3600,exact,exact+3600],end:exact+7200,num:1,den:90000};
        let t=204820./25.;
        // 8192.8 s in binary floating arithmetic times 90000
        // misses the mathematically integral native tick by > 1e-7.
        assert_eq!(clock.at(t),Some(2));
        assert_eq!(clock.at(t-0.01/90000.),Some(1),"do not snap a genuine fractional tick");
        assert_eq!(clock.at(t+0.01/90000.),Some(2));
        assert_eq!(clock.at(clock.duration()),None);
        assert!(tick_uncertainty(1e12)>MAX_TICK_UNCERTAINTY);
    }
}
