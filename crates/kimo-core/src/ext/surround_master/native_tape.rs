//! Opt-in native discrete tape clock (pitch follows playback rate). Source
//! alignment and HQ rational anti-alias conversion stay in native_src; this
//! module computes exact integer positions and reads reverse spans in RAM-
//! bounded blocks, never buffering/reversing an entire recording.
use crate::model::{Clip, TimeMode};
use serde_json::{json, Value};
use std::io::{Read, Seek, SeekFrom};

const SR: u64 = 48000;
const BLOCK_FRAMES: usize = 4096;
const FRAME_BYTES: usize = 24;

fn exact(x:f64,what:&str)->Result<u64,String>{
    let x=crate::audio::snap_sample(x);
    if !x.is_finite()||x<0.||x>=9_007_199_254_740_992.||x>=usize::MAX as f64/FRAME_BYTES as f64||x.fract()!=0.{
        return Err(format!("native tape {what} must be on an exact addressable integer sample lattice"))
    }
    Ok(x as u64)
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Clock{
    pub start:u64,
    pub count:u64,
    retimed_in:u64,
    pub reverse:bool,
    pub speed:f64,
}
#[derive(Clone,Copy,Debug)]
pub(super) struct Window{
    pub first:u64,
    pub end:u64,
    pub effective_rate:u32,
}
impl Clock{
    pub fn new(c:&Clip)->Result<Self,String>{
        if !(c.speed.is_finite()&&c.speed>0.)||c.time_remap.is_some()||c.speed_curve.is_some()||c.analytic_speed_curve.is_some(){return Err("native tape supports only finite positive constant-rate normal/reverse playback; print nonlinear time remaps first".into())}
        if c.audio.lead!=0.||c.audio.tail!=0.{return Err("native tape reverse or nonunity speed does not support split-edit audio extensions".into())}
        let reverse=match &c.time_mode{TimeMode::Normal=>false,TimeMode::Reverse=>true,TimeMode::Freeze{..}=>return Err("native tape freeze is not supported; unlink/mute or print the sound first".into())};
        let start=exact(c.start*SR as f64,"timeline start")?;
        let count=exact(c.duration*SR as f64,"timeline duration")?;
        if count==0{return Err("native tape clip must occupy at least one sample".into())}
        start.checked_add(count).ok_or("native tape timeline endpoint overflow")?;
        // Resampling is performed continuously from media origin. The source
        // in-point must land on that *retimed* output lattice. We never round
        // a fractional phase differently at successive crops or rate edits.
        let retimed_in=exact(c.in_point*SR as f64/c.speed,"source in-point divided by speed")?;
        retimed_in.checked_add(count).ok_or("native tape source endpoint overflow")?;
        Ok(Self{start,count,retimed_in,reverse,speed:c.speed})
    }
    pub fn window(self,rate:u32,local:u64,count:u64)->Result<Window,String>{
        let end=local.checked_add(count).ok_or("native tape local endpoint overflow")?;
        if count==0||end>self.count{return Err("native tape window outside clip sample range".into())}
        let effective=exact(rate as f64*self.speed,"effective input rate")?;
        if !(8000..=384000).contains(&effective){return Err("native tape effective sample rate must be 8000..384000 Hz".into())}
        let effective_rate=effective as u32;
        if !super::native_src::exact_phases(effective_rate){return Err("native tape effective rate needs more than 4096 exact rational SRC phases; choose another rate or print the clip first".into())}
        let offset=if self.reverse{self.count-end}else{local};
        let first=self.retimed_in.checked_add(offset).ok_or("native tape origin overflow")?;
        let end=first.checked_add(count).ok_or("native tape end overflow")?;
        if end>=9_007_199_254_740_992||end>usize::MAX as u64/FRAME_BYTES as u64{return Err("native tape decode range exceeds addressable length".into())}
        Ok(Window{first,end,effective_rate})
    }
    pub fn report(self,c:&Clip,rate:u32,w:Window)->Value{
        json!({"clip_id":c.id,"source_rate":rate,"effective_tape_rate":w.effective_rate,"speed":self.speed,"direction":if self.reverse{"reverse"}else{"forward"},"pitch":"tape_varispeed", "clip_start_sample":self.start,"clip_sample_frames":self.count,"retimed_source_in_sample":self.retimed_in,"rendered_source_span":[w.first,w.end]})
    }
}

/// Bounded diagnostic report, not another per-sample or per-clip spool.
/// Every selected clip is processed; expose a truncation count if unusually
/// many edited tape clips exceed the metadata budget.
#[derive(Default)]
pub(super) struct Audit { clips:Vec<Value>, count:usize }
impl Audit {
    pub fn record(&mut self,clock:Clock,c:&Clip,rate:u32,window:Window)->Result<(),String>{
        self.count=self.count.checked_add(1).ok_or("native tape clip count overflow")?;
        if self.clips.len()<256{
            crate::audio::reserve_audio(4096).map_err(|e|e.to_string())?;
            self.clips.push(clock.report(c,rate,window));
        }
        Ok(())
    }
    pub fn finish(self)->Option<Value>{
        let truncated=self.count.saturating_sub(self.clips.len());
        (self.count!=0).then(||json!({"processed_clip_count":self.count,"reported_clips":self.clips,"truncated_count":truncated}))
    }
}

/// Reverse an already rate-conformed ascending sample span from disk, one
/// fixed-size block at a time. Each frame is copied verbatim, channels stay
/// interleaved in their original order. No chunk-local resampler or pitch
/// reset, no per-sample seek and no full-recording allocation.
pub(super) struct Backwards{
    remaining:u64,
    pos:usize,
    block:Vec<u8>,
}
impl Backwards{
    pub fn new(frames:u64)->Result<Self,String>{
        if frames==0{return Err("empty native tape reverse span".into())}
        crate::audio::reserve_audio(BLOCK_FRAMES*FRAME_BYTES).map_err(|e|e.to_string())?;
        Ok(Self{remaining:frames,pos:0,block:vec![0;BLOCK_FRAMES*FRAME_BYTES]})
    }
    pub fn read(&mut self,source:&mut (impl Read+Seek))->Result<[u8;FRAME_BYTES],String>{
        if self.pos==0{
            crate::guard::check();
            let n=self.remaining.min(BLOCK_FRAMES as u64);
            if n==0{return Err("native tape reverse sample span exhausted".into())}
            self.remaining-=n;
            let at=self.remaining.checked_mul(FRAME_BYTES as u64).ok_or("native tape reverse byte offset overflow")?;
            self.pos=n as usize*FRAME_BYTES;
            source.seek(SeekFrom::Start(at)).and_then(|_|source.read_exact(&mut self.block[..self.pos])).map_err(|e|format!("read native tape reverse block: {e}"))?;
        }
        self.pos-=FRAME_BYTES;
        Ok(self.block[self.pos..self.pos+FRAME_BYTES].try_into().unwrap())
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::commands::{dispatch,Session};
    use std::io::Cursor;
    fn clip()->Clip{
        let mut s=Session::new();let t=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
        let c=dispatch(&mut s,"add_clip",&json!({"track_id":t,"source_type":"solid","color":[0.,0.,0.,1.],"start":10./48000.,"duration":9000./48000.})).unwrap()["clip_id"].as_str().unwrap().to_string();
        s.project.find_clip(&c).unwrap().clone()
    }
    #[test]
    fn exact_clip_source_and_reverse_crop_clock(){
        let mut c=clip();c.speed=1.5;c.in_point=30./48000.;
        let clock=Clock::new(&c).unwrap();let full=clock.window(48000,0,9000).unwrap();let crop=clock.window(48000,61,5000).unwrap();
        assert_eq!((full.first,full.end,full.effective_rate),(20,9020,72000));assert_eq!((crop.first,crop.end),(81,5081));
        c.time_mode=TimeMode::Reverse;
        let reverse=Clock::new(&c).unwrap();let crop=reverse.window(48000,61,5000).unwrap();
        assert_eq!((crop.first,crop.end),(20+9000-5061,20+9000-61));
        assert!(reverse.window(48000,8999,2).is_err());
        c.in_point=31./48000.;assert!(Clock::new(&c).is_err());
        c.in_point=30./48000.;c.start=10.5/48000.;assert!(Clock::new(&c).is_err());
        c.start=10./48000.;c.audio.lead=1./48000.;assert!(Clock::new(&c).is_err());
        c.audio.lead=0.;c.time_mode=TimeMode::Freeze{at:0.};assert!(Clock::new(&c).is_err());
        c.time_mode=TimeMode::Normal;c.speed=1000./1001.;c.in_point=0.;assert!(Clock::new(&c).unwrap().window(48000,0,3).is_err());
    }
    #[test]
    fn native_reverse_spool_preserves_all_channels_across_blocks(){
        let n=BLOCK_FRAMES as u64*2+13;
        let bytes=(0..n).flat_map(|i|(0..6).flat_map(move|ch|((i as f32)*7.+ch as f32).to_le_bytes())).collect::<Vec<_>>();
        let mut f=Cursor::new(bytes.clone());let mut r=Backwards::new(n).unwrap();
        for i in (0..n as usize).rev(){assert_eq!(&r.read(&mut f).unwrap(),&bytes[i*FRAME_BYTES..(i+1)*FRAME_BYTES]);}
        assert!(r.read(&mut f).is_err());
        let mut partial=Cursor::new(vec![0u8;23]);assert!(Backwards::new(1).unwrap().read(&mut partial).is_err());
    }
}
