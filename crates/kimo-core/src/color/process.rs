//! Bounded stdout capture for local header inspection commands.
use std::{process::{Command,Stdio},thread,sync::mpsc,io::{Read,Write},time::{Duration,Instant}};
#[path="process/owned_child.rs"] mod owned_child;
use owned_child::OwnedChild;
#[cfg(test)] #[path="process/test_child.rs"] pub(crate) mod test_child;
struct Capture{child:OwnedChild,reader:Option<thread::JoinHandle<()>>,errors:Option<thread::JoinHandle<()>>,stderr:std::sync::Arc<std::sync::Mutex<Vec<u8>>>,strict_errors:Option<StrictStderr>}
impl Drop for Capture{fn drop(&mut self){self.child.stop();if let Some(h)=self.reader.take(){let _=h.join();}if let Some(h)=self.errors.take(){let _=h.join();}if let Some(mut e)=self.strict_errors.take(){e.join_after_stop();}}}
/// How much of a failed capture command's stderr its error message keeps (the end, where ffmpeg says why).
const CAPTURE_STDERR:usize=2048;
impl Capture{fn failed(&mut self,status:std::process::ExitStatus)->String{if let Some(h)=self.errors.take(){let _=h.join();}let tail=self.stderr.lock().map(|v|String::from_utf8_lossy(&v).trim().to_string()).unwrap_or_default();if tail.is_empty(){format!("capture command failed: {status}")}else{format!("capture command failed: {status}; stderr: {tail}")}}}
/// Drain a child's stderr on a thread, keeping its last CAPTURE_STDERR bytes (a full pipe would otherwise stall the child).
fn drain_stderr(child:&mut OwnedChild)->(Option<thread::JoinHandle<()>>,std::sync::Arc<std::sync::Mutex<Vec<u8>>>){
 let tail=std::sync::Arc::new(std::sync::Mutex::new(Vec::with_capacity(CAPTURE_STDERR)));let Some(mut errs)=child.take_stderr() else{return(None,tail)};let sink=tail.clone();
 (Some(crate::guard::spawn_with_token(move||{let mut b=[0u8;512];while let Ok(n)=errs.read(&mut b){if n==0{break}if let Ok(mut t)=sink.lock(){let excess=t.len().saturating_add(n).saturating_sub(CAPTURE_STDERR);if excess>0{let k=excess.min(t.len());t.drain(..k);}t.extend_from_slice(&b[..n.min(CAPTURE_STDERR)]);}}})),tail)
}
/// Opt-in readers invoke native tools with error-only diagnostics (-v
/// error). FFmpeg/ffprobe can log decoder corruption and still exit zero
/// with concealed complete pictures. Drain concurrently, retain a bounded
/// tail, and require the complete diagnostic stream to be empty at finish.
/// The owner kills/reaps descendants before joining on an error/drop.
struct StrictStderr{rx:mpsc::Receiver<Result<Vec<u8>,String>>,reader:Option<thread::JoinHandle<()>>}
impl StrictStderr{
 fn start(child:&mut OwnedChild)->Result<Self,String>{
  let mut errs=child.take_stderr().ok_or("strict native stderr pipe missing")?;let(tx,rx)=mpsc::channel();
  let reader=crate::guard::spawn_with_token(move||{let result=(||->Result<Vec<u8>,String>{let mut tail=Vec::with_capacity(CAPTURE_STDERR);let mut b=[0u8;512];loop{match errs.read(&mut b){Ok(0)=>return Ok(tail),Ok(n)=>{let excess=tail.len().saturating_add(n).saturating_sub(CAPTURE_STDERR);if excess>0{let k=excess.min(tail.len());tail.drain(..k);}tail.extend_from_slice(&b[..n]);},Err(e) if e.kind()==std::io::ErrorKind::Interrupted=>continue,Err(e)=>return Err(format!("strict native diagnostic read failed: {e}"))}}})();let _=tx.send(result);});
  Ok(Self{rx,reader:Some(reader)})
 }
 fn finish(&mut self,deadline:Instant)->Result<(),String>{
  let result=loop{crate::guard::check();let remaining=deadline.saturating_duration_since(Instant::now());if remaining.is_zero(){return Err("strict native diagnostic deadline exceeded".into());}match self.rx.recv_timeout(remaining.min(Duration::from_millis(100))){Ok(r)=>break r,Err(mpsc::RecvTimeoutError::Timeout)=>continue,Err(_)=>return Err("strict native diagnostic reader disconnected".into())}};
  if let Some(h)=self.reader.take(){h.join().map_err(|_|"strict native diagnostic reader failed".to_string())?;}
  let tail=result?;if !tail.is_empty(){return Err(format!("strict native media error diagnostic on stderr: {}",String::from_utf8_lossy(&tail).trim()));}Ok(())
 }
 fn join_after_stop(&mut self){if let Some(h)=self.reader.take(){let _=h.join();}}
}
/// Strict error-level probe/capture. Ordinary legacy capture deliberately
/// keeps its prior stderr/exit behavior; callers choose this profile.
pub(crate) fn capture_strict(cmd:&mut Command,max:usize,timeout:Duration)->Result<Vec<u8>,String>{
 if max==0||max>16*1024*1024||timeout.is_zero(){return Err("invalid strict capture bounds".into())}capture_bounded(cmd,max,timeout,true)
}
pub fn capture(cmd:&mut Command,max:usize,timeout:Duration)->Result<Vec<u8>,String>{
 if max==0||max>16*1024*1024||timeout.is_zero(){return Err("invalid capture bounds".into())}capture_bounded(cmd,max,timeout,false)
}
pub(crate) fn decode_capture(cmd:&mut Command,max:usize,deadline:Duration)->Result<Vec<u8>,String>{
 if max==0||max>decode_capture_cap()||deadline.is_zero(){return Err(format!("decode needs {} MB, over the {} MB decode cap (a quarter of the memory budget; raise KIMO_MEM_MB)",max>>20,decode_capture_cap()>>20))}capture_bounded(cmd,max,deadline,false)
}
/// One decode may use up to a quarter of the memory budget (at least the old 256 MB): a 30-minute WAV decodes whole.
pub(crate) fn decode_capture_cap()->usize{(crate::guard::limits().mem_bytes/4).max(256*1024*1024)}
pub(crate) fn decode_deadline(frames:usize)->Duration{Duration::from_secs(30u64.saturating_add((frames as u64).saturating_mul(2)).min(crate::guard::limits().timeout_s))}
/// Read a pipe to its end (or one byte past `max`) in 64 KB reads. A single read into a huge buffer, which is what
/// read_to_end does with a capacity of hundreds of MB, is very slow on a Windows pipe: one 64-frame 720p decode batch
/// (236 MB) took about 3 s that way against 0.3 s for ffmpeg itself; read in 64 KB pieces it takes about the same as ffmpeg.
fn read_chunked(r:&mut impl Read,bytes:&mut Vec<u8>,max:usize)->Result<(),String>{
 const CH:usize=64*1024;let mut chunk=vec![0u8;CH];
 loop{let want=CH.min(max+1-bytes.len().min(max+1));if want==0{return Ok(())}
  match r.read(&mut chunk[..want]){Ok(0)=>return Ok(()),Ok(k)=>bytes.extend_from_slice(&chunk[..k]),Err(e) if e.kind()==std::io::ErrorKind::Interrupted=>continue,Err(e)=>return Err(e.to_string())}}
}
fn capture_bounded(cmd:&mut Command,max:usize,timeout:Duration,strict:bool)->Result<Vec<u8>,String>{
 let deadline=Instant::now().checked_add(timeout).ok_or("capture deadline overflow")?;crate::guard::reserve(max+1);let mut child=OwnedChild::spawn(cmd.stdout(Stdio::piped()).stderr(Stdio::piped())).map_err(|e|e.to_string())?;let mut output=child.take_stdout().ok_or("capture stdout missing")?;let (errors,stderr,strict_errors)=if strict{(None,std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),Some(StrictStderr::start(&mut child)?))}else{let (e,s)=drain_stderr(&mut child);(e,s,None)};let(tx,rx)=mpsc::channel();let reader=crate::guard::spawn_with_token(move||{let mut bytes=Vec::with_capacity(max+1);let result=read_chunked(&mut output,&mut bytes,max).and_then(|_|if bytes.len()>max{Err("capture stdout limit exceeded".into())}else{Ok(bytes)});let _=tx.send(result);});let mut c=Capture{child,reader:Some(reader),errors,stderr,strict_errors};
 let bytes=loop{crate::guard::check();let remaining=deadline.saturating_duration_since(Instant::now());if remaining.is_zero(){return Err("capture deadline exceeded".into())}match rx.recv_timeout(remaining.min(Duration::from_millis(100))){Ok(v)=>break v?,Err(mpsc::RecvTimeoutError::Timeout)=>{c.child.try_wait().map_err(|e|e.to_string())?;continue},Err(_)=>return Err("capture reader disconnected".into())}};
 loop{crate::guard::check();if let Some(status)=c.child.try_wait().map_err(|e|e.to_string())?{if let Some(e)=&mut c.strict_errors{e.finish(deadline)?;}if !status.success(){return Err(c.failed(status))}return Ok(bytes)}let remaining=deadline.saturating_duration_since(Instant::now());if remaining.is_zero(){return Err("capture deadline exceeded after stdout".into())}thread::sleep(remaining.min(Duration::from_millis(20)));}
}
#[cfg(test)]mod tests{use super::*;
#[test]fn chunked_read_keeps_every_byte_and_stops_one_past_the_limit(){let data:Vec<u8>=(0..200_000u32).map(|i|(i%251) as u8).collect();let mut out=vec![];read_chunked(&mut &data[..],&mut out,data.len()).unwrap();assert_eq!(out,data);let mut cut=vec![];read_chunked(&mut &data[..],&mut cut,1000).unwrap();assert_eq!(cut.len(),1001,"one byte past max, so the caller can tell the limit was exceeded");}
#[test]fn capture_success_and_limits(){assert_eq!(capture(test_child::command("print").arg("test"),100,Duration::from_secs(2)).unwrap(),b"test");assert!(capture(test_child::command("print").arg("long-output"),2,Duration::from_secs(2)).is_err());assert!(capture(&mut test_child::command("fail"),100,Duration::from_secs(2)).is_err());}
#[test]fn stalled_capture_is_reaped(){let path=std::env::temp_dir().join(format!("kimo-capture-pid-{}",std::process::id()));let mut cmd=test_child::command("sleep");cmd.arg(&path);let start=Instant::now();assert!(capture(&mut cmd,1024,test_child::STALL_DEADLINE).unwrap_err().contains("deadline"));assert!(start.elapsed()<test_child::MAX_REAP);test_child::assert_marker_reaped(&path);}

#[test]fn decode_capture_limits_are_separate(){assert!(capture(test_child::command("print").arg("x"),16*1024*1024+1,Duration::from_secs(1)).is_err());assert_eq!(decode_capture(test_child::command("print").arg("x"),16*1024*1024+1,Duration::from_secs(1)).unwrap(),b"x");assert!(decode_capture(&mut test_child::command("success"),decode_capture_cap()+1,Duration::from_secs(1)).is_err());assert!(decode_capture_cap()>=256*1024*1024);assert!(decode_capture(&mut test_child::command("success"),1,Duration::ZERO).is_err());assert!(decode_deadline(1)<=decode_deadline(100));assert!(decode_deadline(usize::MAX).as_secs()<=crate::guard::limits().timeout_s);}
#[test]fn normal_decode_capture_hash_and_bytes_match_prior_read(){use std::hash::{Hash,Hasher};let args=["-v","error","-f","lavfi","-i","testsrc2=s=32x16:r=25:d=0.4","-frames:v","10","-f","rawvideo","-pix_fmt","rgba","-"];let prior=Command::new("ffmpeg").args(args).output().unwrap();assert!(prior.status.success());let after=decode_capture(Command::new("ffmpeg").args(args),32*16*4*10,decode_deadline(10)).unwrap();assert_eq!(after.len(),32*16*4*10);let hash=|b:&[u8]|{let mut h=std::collections::hash_map::DefaultHasher::new();b.hash(&mut h);h.finish()};assert_eq!(hash(&prior.stdout),hash(&after));assert_eq!(prior.stdout,after);}
#[test]fn stalled_decode_capture_is_reaped(){let path=std::env::temp_dir().join(format!("kimo-decode-capture-pid-{}",std::process::id()));let mut cmd=test_child::command("sleep");cmd.arg(&path);let start=Instant::now();assert!(decode_capture(&mut cmd,1024,test_child::STALL_DEADLINE).unwrap_err().contains("deadline"));assert!(start.elapsed()<test_child::MAX_REAP);test_child::assert_marker_reaped(&path);}
}

/// Rendezvous reader keeps at most main-held + worker-held raw frames.
pub(crate) struct DecodeStream{child:OwnedChild,rx:Option<mpsc::Receiver<Result<Option<Vec<u8>>,String>>>,reader:Option<thread::JoinHandle<()>>,deadline:Instant,exact_eof:bool,eof_verified:bool,strict_errors:Option<StrictStderr>}
impl DecodeStream{
 pub(crate) fn new(cmd:&mut Command,frame_bytes:usize,frames:usize,timeout:Duration)->Result<Self,String>{
  Self::new_with_eof(cmd,frame_bytes,frames,timeout,false)
 }
 /// Native source measurements additionally require actual stdout EOF after
 /// the reviewed last picture, never silently accept an unexpected extra byte.
 pub(crate) fn new_exact(cmd:&mut Command,frame_bytes:usize,frames:usize,timeout:Duration)->Result<Self,String>{
  Self::new_with_eof(cmd,frame_bytes,frames,timeout,true)
 }
 fn new_with_eof(cmd:&mut Command,frame_bytes:usize,frames:usize,timeout:Duration,exact_eof:bool)->Result<Self,String>{
  if frame_bytes==0||frames==0||timeout.is_zero()||frame_bytes.checked_mul(frames).filter(|n|*n<=256*1024*1024).is_none(){return Err("invalid native stream bounds".into())}
  Self::spawn_bounded(cmd,frame_bytes,frames,timeout,false,exact_eof)
 }
 /// An exclusively owned continuation never stores the entire decode: its
 /// rendezvous reader retains at most one upcoming frame, while the caller
 /// independently bounds each admitted window. Absolute process lifetime
 /// and per-window deadlines remain finite, and Drop reaps the process tree.
 pub(crate) fn new_continuation(cmd:&mut Command,frame_bytes:usize,frames:usize,timeout:Duration)->Result<Self,String>{
  if frame_bytes==0||frame_bytes>64*1024*1024||frames==0||frames>216_000||timeout.is_zero()||timeout>Duration::from_secs(600){return Err("invalid sequential native decoder bounds".into())}
  Self::spawn_bounded(cmd,frame_bytes,frames,timeout,false,false)
 }
 /// Exact sealed measurement stream: error-only diagnostics are evidence of
 /// an unsupported/corrupt picture even if all frame bytes and exit status
 /// look complete. Require diagnostic pipe EOF and silence before publish.
 pub(crate) fn new_continuation_strict(cmd:&mut Command,frame_bytes:usize,frames:usize,timeout:Duration)->Result<Self,String>{
  if frame_bytes==0||frame_bytes>64*1024*1024||frames==0||frames>216_000||timeout.is_zero()||timeout>Duration::from_secs(600){return Err("invalid strict sequential native decoder bounds".into())}
  Self::spawn_bounded(cmd,frame_bytes,frames,timeout,true,false)
 }
 fn spawn_bounded(cmd:&mut Command,frame_bytes:usize,frames:usize,timeout:Duration,strict:bool,exact_eof:bool)->Result<Self,String>{
  let deadline=Instant::now().checked_add(timeout).ok_or("native deadline overflow")?;
  crate::guard::reserve(frame_bytes.checked_mul(2).ok_or("native queue allocation overflow")?);
  let mut child=OwnedChild::spawn(cmd.stdout(Stdio::piped()).stderr(if strict{Stdio::piped()}else{Stdio::null()})).map_err(|e|e.to_string())?;let strict_errors=if strict{Some(StrictStderr::start(&mut child)?)}else{None};
  let mut output=child.take_stdout().ok_or("native stdout missing")?;let(tx,rx)=mpsc::sync_channel(0);
  let reader=crate::guard::spawn_with_token(move||{for _ in 0..frames{let mut frame=vec![0u8;frame_bytes];let mut have=0;while have<frame_bytes{match output.read(&mut frame[have..]){Ok(0)=>break,Ok(n)=>have+=n,Err(e)=>{let _=tx.send(Err(e.to_string()));return}}}if have==0{let _=tx.send(if exact_eof{Err("native decode ended before exact span".into())}else{Ok(None)});return}if have!=frame_bytes{let _=tx.send(Err("truncated native decode".into()));return}if tx.send(Ok(Some(frame))).is_err(){return}}
   if exact_eof{let mut extra=[0u8;1];match output.read(&mut extra){Ok(0)=>{},Ok(_)=>{let _=tx.send(Err("unexpected bytes after exact native decode span".into()));return},Err(e)=>{let _=tx.send(Err(e.to_string()));return}}}
   let _=tx.send(Ok(None));});
  Ok(Self{child,rx:Some(rx),reader:Some(reader),deadline,strict_errors,exact_eof,eof_verified:false})
 }
 pub(crate) fn next(&mut self)->Result<Option<Vec<u8>>,String>{self.next_until(self.deadline)}
 pub(crate) fn next_until(&mut self,window_deadline:Instant)->Result<Option<Vec<u8>>,String>{let deadline=self.deadline.min(window_deadline);loop{crate::guard::check();let remaining=deadline.saturating_duration_since(Instant::now());if remaining.is_zero(){return Err("native decode deadline exceeded".into())}match self.rx.as_ref().ok_or("native reader closed")?.recv_timeout(remaining.min(Duration::from_millis(100))){Ok(v)=>{if self.exact_eof&&matches!(&v,Ok(None)){self.eof_verified=true;}return v},Err(mpsc::RecvTimeoutError::Timeout)=>{self.child.try_wait().map_err(|e|e.to_string())?;continue},Err(_)=>return Err("native reader disconnected".into())}}}
 pub(crate) fn finish(&mut self)->Result<(),String>{self.finish_until(self.deadline)}
 pub(crate) fn finish_until(&mut self,window_deadline:Instant)->Result<(),String>{if self.exact_eof&&!self.eof_verified{return Err("exact native decode EOF must be consumed before finish".into())}self.rx.take();let deadline=self.deadline.min(window_deadline);loop{crate::guard::check();if let Some(status)=self.child.try_wait().map_err(|e|e.to_string())?{if let Some(e)=&mut self.strict_errors{e.finish(deadline)?;}return if status.success(){Ok(())}else{Err("native media decode failed".into())}}let remaining=deadline.saturating_duration_since(Instant::now());if remaining.is_zero(){return Err("native decode deadline exceeded after stdout".into())}thread::sleep(remaining.min(Duration::from_millis(20)));}}
}
impl Drop for DecodeStream{fn drop(&mut self){self.rx.take();self.child.stop();if let Some(reader)=self.reader.take(){let _=reader.join();}if let Some(mut e)=self.strict_errors.take(){e.join_after_stop();}}}
#[cfg(test)]mod stream_tests{use super::*;
#[test]fn stream_exact_frames_and_partial_rejection(){let mut s=DecodeStream::new(test_child::command("print").arg("abcdefgh"),4,2,Duration::from_secs(2)).unwrap();assert_eq!(s.next().unwrap().unwrap(),b"abcd");assert_eq!(s.next().unwrap().unwrap(),b"efgh");assert!(s.next().unwrap().is_none());s.finish().unwrap();let mut s=DecodeStream::new(test_child::command("print").arg("abc"),4,1,Duration::from_secs(2)).unwrap();assert!(s.next().unwrap_err().contains("truncated"));}
#[test]fn exact_native_stream_checks_actual_eof(){let mut s=DecodeStream::new_exact(test_child::command("print").arg("abcdefgh"),4,2,Duration::from_secs(2)).unwrap();assert_eq!(s.next().unwrap().unwrap(),b"abcd");assert_eq!(s.next().unwrap().unwrap(),b"efgh");assert!(s.next().unwrap().is_none());s.finish().unwrap();
 let mut s=DecodeStream::new_exact(test_child::command("print").arg("abcdefghi"),4,2,Duration::from_secs(2)).unwrap();assert!(s.next().unwrap().is_some());assert!(s.next().unwrap().is_some());assert!(s.next().unwrap_err().contains("unexpected bytes"));}
#[test]fn exact_native_stream_refuses_short_or_unconsumed_terminal_and_failed_child(){
 let mut s=DecodeStream::new_exact(test_child::command("print").arg("abcd"),4,2,Duration::from_secs(2)).unwrap();assert!(s.next().unwrap().is_some());assert!(s.next().unwrap_err().contains("ended before exact span"));
 let mut s=DecodeStream::new_exact(test_child::command("print").arg("abcd"),4,1,Duration::from_secs(2)).unwrap();assert!(s.next().unwrap().is_some());assert!(s.finish().unwrap_err().contains("EOF must be consumed"));assert!(s.next().unwrap().is_none());s.finish().unwrap();
 let mut s=DecodeStream::new_exact(&mut test_child::command("print-fail"),4,1,Duration::from_secs(2)).unwrap();assert!(s.next().unwrap().is_some());assert!(s.next().unwrap().is_none());assert!(s.finish().unwrap_err().contains("native media decode failed"));
}
#[test]fn exact_native_stream_stalled_terminal_is_reaped(){
 let mut s=DecodeStream::new_exact(&mut test_child::command("print-sleep"),4,1,test_child::STALL_DEADLINE).unwrap();let id=s.child.id();let start=Instant::now();assert_eq!(s.next().unwrap().unwrap(),b"abcd");assert!(s.next().unwrap_err().contains("deadline"));drop(s);assert!(start.elapsed()<test_child::MAX_REAP);test_child::assert_reaped(id);
}
#[test]fn stalled_stream_killed_reaped_and_joined(){let mut s=DecodeStream::new(&mut test_child::command("sleep"),4,1,test_child::STALL_DEADLINE).unwrap();let id=s.child.id();let start=Instant::now();assert!(s.next().unwrap_err().contains("deadline"));drop(s);assert!(start.elapsed()<test_child::MAX_REAP);test_child::assert_reaped(id);}
#[test]fn blocked_channel_drop_joins(){let s=DecodeStream::new(test_child::command("print").arg("abcdefgh"),4,2,Duration::from_secs(2)).unwrap();let id=s.child.id();thread::sleep(Duration::from_millis(40));let start=Instant::now();drop(s);assert!(start.elapsed()<test_child::MAX_REAP);test_child::assert_reaped(id);}
#[test]fn normal_native_stream_matches_previous_read(){for pix in ["rgba64le","gbrapf32le"]{let args=["-v","error","-f","lavfi","-i","testsrc2=s=32x16:r=25:d=0.4","-frames:v","10","-f","rawvideo","-pix_fmt",pix,"-"];let prior=Command::new("ffmpeg").args(args).output().unwrap();assert!(prior.status.success());let frame_bytes=32*16*if pix=="rgba64le"{8}else{16};let mut s=DecodeStream::new(Command::new("ffmpeg").args(args),frame_bytes,10,decode_deadline(10)).unwrap();let mut after=Vec::new();while let Some(frame)=s.next().unwrap(){after.extend(frame)}s.finish().unwrap();assert_eq!(after,prior.stdout);}}
}
#[cfg(test)]mod continuation_stream_tests{use super::*;
#[test]fn continuation_reader_admits_bounded_queue_not_entire_movie_and_reaps_short_source(){let mut s=DecodeStream::new_continuation(test_child::command("print").arg("abcd"),1<<20,1024,Duration::from_secs(2)).unwrap();let id=s.child.id();assert!(s.next_until(Instant::now()+Duration::from_secs(1)).unwrap_err().contains("truncated"));drop(s);test_child::assert_reaped(id);}
#[test]fn continuation_window_deadline_reaps_stalled_process(){let mut s=DecodeStream::new_continuation(&mut test_child::command("sleep"),4,1024,Duration::from_secs(30)).unwrap();let id=s.child.id();let start=Instant::now();assert!(s.next_until(start+test_child::STALL_DEADLINE).unwrap_err().contains("deadline"));drop(s);assert!(start.elapsed()<test_child::MAX_REAP);test_child::assert_reaped(id);}
}
#[cfg(test)]mod stream_exit_tests{use super::*;
#[test]fn stream_exit_deadline_after_stdout(){let mut s=DecodeStream::new(&mut test_child::command("print-sleep"),4,1,test_child::STALL_DEADLINE).unwrap();let id=s.child.id();assert_eq!(s.next().unwrap().unwrap(),b"abcd");assert!(s.next().unwrap().is_none());assert!(s.finish().unwrap_err().contains("after stdout"));drop(s);test_child::assert_reaped(id);}
#[test]fn stream_failed_exit_is_not_success(){let mut s=DecodeStream::new(&mut test_child::command("print-fail"),4,1,Duration::from_secs(2)).unwrap();assert_eq!(s.next().unwrap().unwrap(),b"abcd");assert!(s.next().unwrap().is_none());assert!(s.finish().is_err());}
}

/// Joined encoder writer, one acknowledged frame in flight, bounded stderr tail.
/// Timeline rendering and pipe backpressure are different clocks: a responsive
/// child can be waiting for a legitimately expensive frame to be produced.
pub(crate) struct EncodeStream {
    child:OwnedChild,
    tx:Option<mpsc::SyncSender<Vec<u8>>>,
    ack:mpsc::Receiver<Result<(),String>>,
    writer:Option<thread::JoinHandle<()>>,
    errors:Option<thread::JoinHandle<()>>,
    stderr:std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    deadline:Instant,
    // None preserves the existing absolute command/image timeout behavior.
    write_idle:Option<Duration>,
    drain_idle:Option<Duration>,
    max_frame:usize,
}
pub(crate) fn encode_deadline(frames:usize)->Duration {
    Duration::from_secs(30u64.saturating_add((frames as u64).saturating_mul(2)).min(crate::guard::limits().export_timeout_s))
}
impl EncodeStream {
    pub(crate) fn new(cmd:&mut Command,max_frame:usize,timeout:Duration)->Result<Self,String>{
        Self::with_timing(cmd,max_frame,timeout,None,None)
    }
    /// A finite whole-export limit (also enforced by the tool's cancellation
    /// token) includes producer time, unlike the individual pipe operation
    /// limit. Allow up to 60 seconds for each submitted raw frame to be
    /// acknowledged and a bounded 30..120s final encoder drain. Neither
    /// clock extends the configured export deadline.
    pub(crate) fn new_rendered(cmd:&mut Command,max_frame:usize,frames:usize)->Result<Self,String>{
        let total=Duration::from_secs(crate::guard::limits().export_timeout_s);
        let write_idle=Duration::from_secs(60).min(total);
        let drain_idle=encode_deadline(frames).min(Duration::from_secs(120)).min(total);
        Self::with_timing(cmd,max_frame,total,Some(write_idle),Some(drain_idle))
    }
    fn with_timing(cmd:&mut Command,max_frame:usize,timeout:Duration,write_idle:Option<Duration>,drain_idle:Option<Duration>)->Result<Self,String>{
        if max_frame==0||max_frame>256*1024*1024||timeout.is_zero()||
            write_idle.is_some_and(|v|v.is_zero())||drain_idle.is_some_and(|v|v.is_zero()){
            return Err("invalid encoder bounds".into())
        }
        crate::guard::reserve(max_frame.checked_mul(2).ok_or("encoder buffer overflow")?);
        let deadline=Instant::now().checked_add(timeout).ok_or("encoder deadline overflow")?;
        let mut child=OwnedChild::spawn(cmd.stdin(Stdio::piped()).stderr(Stdio::piped())).map_err(|e|e.to_string())?;
        let mut input=child.take_stdin().ok_or("encoder stdin missing")?;
        let mut errors=child.take_stderr().ok_or("encoder stderr missing")?;
        let stderr=std::sync::Arc::new(std::sync::Mutex::new(Vec::with_capacity(8192)));
        let sink=stderr.clone();
        let error_thread=crate::guard::spawn_with_token(move||{
            let mut b=[0u8;1024];
            while let Ok(n)=errors.read(&mut b){
                if n==0{break}
                if let Ok(mut tail)=sink.lock(){
                    let excess=tail.len().saturating_add(n).saturating_sub(8192);
                    if excess>0{let k=excess.min(tail.len());tail.drain(..k);}
                    tail.extend_from_slice(&b[..n]);
                }
            }
        });
        let(tx,rx)=mpsc::sync_channel::<Vec<u8>>(1);let(at,ack)=mpsc::channel();
        let writer=crate::guard::spawn_with_token(move||{
            while let Ok(frame)=rx.recv(){
                let result=input.write_all(&frame).map_err(|e|e.to_string());let failed=result.is_err();
                if at.send(result).is_err()||failed{break}
            }
        });
        Ok(Self{child,tx:Some(tx),ack,writer:Some(writer),errors:Some(error_thread),stderr,deadline,
            write_idle,drain_idle,max_frame})
    }
    fn diagnostic(&self,error:String)->String{
        let tail=self.stderr.lock().ok().map(|v|String::from_utf8_lossy(&v).trim().to_string()).unwrap_or_default();
        if tail.is_empty(){error}else{format!("{error}; encoder stderr: {tail}")}
    }
    fn check_exit(&mut self)->Result<(),String>{
        if let Some(status)=self.child.try_wait().map_err(|e|e.to_string())?{
            if let Some(h)=self.errors.take(){let _=h.join();}
            return Err(self.diagnostic(format!("encoder exited before completion: {status}")))
        }
        Ok(())
    }
    fn operation_deadline(&self,idle:Option<Duration>)->Instant{
        idle.and_then(|t|Instant::now().checked_add(t)).map_or(self.deadline,|t|t.min(self.deadline))
    }
    fn deadline_error(&self,write:bool)->String{
        let message=if self.write_idle.is_some()&&Instant::now()>=self.deadline{
            "encoder total export deadline exceeded"
        }else if write&&self.write_idle.is_some(){
            "encoder frame write idle deadline exceeded (child pipe backpressure)"
        }else if self.drain_idle.is_some(){
            "encoder final drain deadline exceeded"
        }else if write{"encoder write deadline exceeded"}else{"encoder exit deadline exceeded"};
        self.diagnostic(message.into())
    }
    pub(crate) fn write(&mut self,frame:Vec<u8>)->Result<(),String>{
        if frame.len()!=self.max_frame{return Err("encoder frame size mismatch".into())}
        crate::guard::check();
        self.check_exit()?;
        let deadline=self.operation_deadline(self.write_idle);
        if Instant::now()>=deadline{return Err(self.deadline_error(true))}
        self.tx.as_ref().ok_or("encoder closed")?.try_send(frame).map_err(|e|format!("encoder queue unavailable: {e}"))?;
        loop {
            crate::guard::check();
            let remaining=deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero(){return Err(self.deadline_error(true))}
            match self.ack.recv_timeout(remaining.min(Duration::from_millis(100))){
                Ok(Ok(()))=>return Ok(()),
                Ok(Err(e))=>{
                    self.check_exit()?;
                    return Err(self.diagnostic(format!("encoder write failed: {e}")))
                }
                Err(mpsc::RecvTimeoutError::Timeout)=>self.check_exit()?,
                Err(_)=>{
                    self.check_exit()?;
                    return Err(self.diagnostic("encoder writer disconnected".into()))
                }
            }
        }
    }
    pub(crate) fn finish(&mut self)->Result<(),String>{
        self.tx.take();
        let deadline=self.operation_deadline(self.drain_idle);
        loop{
            crate::guard::check();
            if let Some(status)=self.child.try_wait().map_err(|e|e.to_string())?{
                if let Some(h)=self.errors.take(){let _=h.join();}
                return if status.success(){Ok(())}else{Err(self.diagnostic(format!("encoder failed: {status}")))}
            }
            let remaining=deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero(){return Err(self.deadline_error(false))}
            thread::sleep(remaining.min(Duration::from_millis(20)));
        }
    }
}
impl Drop for EncodeStream{fn drop(&mut self){self.tx.take();self.child.stop();if let Some(h)=self.writer.take(){let _=h.join();}if let Some(h)=self.errors.take(){let _=h.join();}}}
#[cfg(test)]mod encoder_tests{use super::*;
#[test]fn stalled_stdin_deadline_reaps_writer(){let mut e=EncodeStream::new(&mut test_child::command("sleep"),1024*1024,test_child::STALL_DEADLINE).unwrap();let id=e.child.id();let start=Instant::now();assert!(e.write(vec![1;1024*1024]).unwrap_err().contains("deadline"));drop(e);assert!(start.elapsed()<test_child::MAX_REAP);test_child::assert_reaped(id);}
#[test]fn early_encoder_exit_preserves_bounded_stderr(){let mut e=EncodeStream::new(test_child::command("diagnostic").arg("intentional encoder failure"),4,Duration::from_secs(2)).unwrap();let end=Instant::now()+Duration::from_secs(2);while e.child.try_wait().unwrap().is_none(){assert!(Instant::now()<end);thread::sleep(Duration::from_millis(10));}let error=e.write(vec![1;4]).unwrap_err();assert!(error.contains("intentional encoder failure"),"{error}");assert!(error.contains("before completion"));}
#[test]fn finish_nonzero_exit_while_writer_inflight(){let mut e=EncodeStream::new(&mut test_child::command("blocked-exit"),1024*1024,Duration::from_secs(2)).unwrap();e.tx.as_ref().unwrap().try_send(vec![1;1024*1024]).unwrap();let error=e.finish().unwrap_err();assert!(error.contains("blocked writer exit"),"{error}");}
#[test]fn normal_writer_matches_prior_file_bytes(){let args=["-v","error","-y","-f","rawvideo","-pix_fmt","rgba","-s","16x16","-r","25","-i","-","-c:v","ffv1","-pix_fmt","gbrp16le"];let base=std::env::temp_dir().join(format!("kimo-encoder-base-{}.mkv",std::process::id()));let after=std::env::temp_dir().join(format!("kimo-encoder-after-{}.mkv",std::process::id()));let frames:Vec<Vec<u8>>=(0..10).map(|i|vec![i*20;16*16*4]).collect();let mut p=Command::new("ffmpeg").args(args).arg(&base).stdin(Stdio::piped()).spawn().unwrap();let mut input=p.stdin.take().unwrap();for frame in &frames{input.write_all(frame).unwrap()}drop(input);assert!(p.wait().unwrap().success());let mut e=EncodeStream::new(Command::new("ffmpeg").args(args).arg(&after),16*16*4,Duration::from_secs(10)).unwrap();for frame in frames{e.write(frame).unwrap()}e.finish().unwrap();let decode=|path:&std::path::Path|Command::new("ffmpeg").args(["-v","error","-i"]).arg(path).args(["-f","rawvideo","-pix_fmt","rgba64le","-"]).output().unwrap().stdout;assert_eq!(decode(&base),decode(&after));std::fs::remove_file(base).unwrap();std::fs::remove_file(after).unwrap();}
}
#[cfg(test)]mod encoder_unwind_test{use super::*;
#[test]fn writer_reaped_and_joined_on_unwind(){let mut cmd=test_child::command("sleep");let mut id=0;let start=Instant::now();let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{let e=EncodeStream::new(&mut cmd,1024*1024,Duration::from_secs(2)).unwrap();id=e.child.id();e.tx.as_ref().unwrap().try_send(vec![1;1024*1024]).unwrap();thread::sleep(Duration::from_millis(20));panic!("intentional cancellation unwind");}));assert!(result.is_err());assert!(start.elapsed()<test_child::MAX_REAP);test_child::assert_reaped(id);}
}
#[cfg(test)]
mod rendered_clock_tests {
    use super::*;
    use std::sync::atomic::{AtomicU64,Ordering};
    fn output()->std::path::PathBuf{
        static NEXT:AtomicU64=AtomicU64::new(0);
        std::env::temp_dir().join(format!("kimo-slow-producer-{}-{}.bin",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)))
    }
    #[test]
    fn expensive_producer_pause_does_not_consume_next_pipe_idle_budget(){
        let p=output();let idle=test_child::STALL_DEADLINE;
        let mut child=test_child::command("copy");child.arg(&p);
        let mut e=EncodeStream::with_timing(&mut child,4,Duration::from_secs(6),Some(idle),Some(Duration::from_secs(2))).unwrap();
        e.write(b"abcd".to_vec()).unwrap();
        // Simulate legitimate slow native frame preparation between writes,
        // longer than the actual per-write wait.
        thread::sleep(idle+Duration::from_millis(100));
        e.write(b"EFGH".to_vec()).unwrap();
        e.finish().unwrap();
        assert_eq!(std::fs::read(&p).unwrap(),b"abcdEFGH");
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn rendered_stream_real_blocked_pipe_has_a_separate_idle_limit_and_reaps(){
        let mut child=test_child::command("sleep");
        let mut e=EncodeStream::with_timing(&mut child,1024*1024,Duration::from_secs(6),Some(test_child::STALL_DEADLINE),Some(Duration::from_secs(2))).unwrap();
        let id=e.child.id();let start=Instant::now();
        let error=e.write(vec![1;1024*1024]).unwrap_err();
        assert!(error.contains("frame write idle deadline"),"{error}");
        drop(e);assert!(start.elapsed()<test_child::MAX_REAP);
        test_child::assert_reaped(id);
    }
    #[test]
    fn rendered_stream_final_drain_is_bounded_and_reaps(){
        let mut child=test_child::command("sleep");
        let mut e=EncodeStream::with_timing(&mut child,4,Duration::from_secs(6),Some(Duration::from_secs(2)),Some(test_child::STALL_DEADLINE)).unwrap();
        let id=e.child.id();let start=Instant::now();
        let error=e.finish().unwrap_err();
        assert!(error.contains("final drain deadline"),"{error}");
        drop(e);assert!(start.elapsed()<test_child::MAX_REAP);
        test_child::assert_reaped(id);
    }
    #[test]
    fn producer_cannot_reset_finite_whole_export_deadline(){
        let p=output();let mut child=test_child::command("copy");child.arg(&p);
        let total=test_child::STALL_DEADLINE;
        let mut e=EncodeStream::with_timing(&mut child,4,total,Some(Duration::from_secs(2)),Some(Duration::from_secs(2))).unwrap();
        let id=e.child.id();
        thread::sleep(total+Duration::from_millis(100));
        let error=e.write(b"abcd".to_vec()).unwrap_err();
        assert!(error.contains("total export deadline"),"{error}");
        drop(e);test_child::assert_reaped(id);let _=std::fs::remove_file(p);
    }
}
#[cfg(test)]mod encoder_tail_tests{use super::*;
#[test]fn stderr_tail_keeps_last_bytes_and_is_bounded(){let mut e=EncodeStream::new(test_child::command("tail").arg("END-OF-ENCODER-ERROR"),4,Duration::from_secs(2)).unwrap();let error=e.finish().unwrap_err();assert!(error.ends_with("END-OF-ENCODER-ERROR"));assert!(e.stderr.lock().unwrap().len()<=8192);assert!(error.len()<8300);}
#[test]fn wrong_frame_size_does_not_poison_encoder(){let path=std::env::temp_dir().join(format!("kimo-write-size-{}.txt",std::process::id()));let mut e=EncodeStream::new(test_child::command("copy").arg(&path),4,Duration::from_secs(2)).unwrap();assert!(e.write(vec![1;3]).unwrap_err().contains("size mismatch"));e.write(b"test".to_vec()).unwrap();e.finish().unwrap();assert_eq!(std::fs::read(&path).unwrap(),b"test");std::fs::remove_file(path).unwrap();}
}

/// Bounded process exit wait for file-to-file work, with joined stderr drain.
pub(crate) fn wait_command(cmd:&mut Command,timeout:Duration)->Result<(),String>{
 if timeout.is_zero(){return Err("invalid process deadline".into())}let deadline=Instant::now().checked_add(timeout).ok_or("process deadline overflow")?;
 let mut child=OwnedChild::spawn(cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped())).map_err(|e|e.to_string())?;
 let mut errors=child.take_stderr().ok_or("process stderr missing")?;let(tx,rx)=mpsc::channel();
 let reader=crate::guard::spawn_with_token(move||{let mut tail=Vec::with_capacity(8192);let mut b=[0u8;1024];while let Ok(n)=errors.read(&mut b){if n==0{break}let excess=tail.len().saturating_add(n).saturating_sub(8192);if excess>0{tail.drain(..excess);}tail.extend_from_slice(&b[..n]);}let _=tx.send(tail);});
 let mut owner=Capture{child,reader:Some(reader),errors:None,stderr:Default::default(),strict_errors:None};
 let result=(||{loop{crate::guard::check();if let Some(status)=owner.child.try_wait().map_err(|e|e.to_string())?{return if status.success(){Ok(())}else{Err(format!("process failed: {status}"))}}let remaining=deadline.saturating_duration_since(Instant::now());if remaining.is_zero(){return Err("process deadline exceeded".into())}thread::sleep(remaining.min(Duration::from_millis(100)));}})();
 owner.child.stop();if let Some(h)=owner.reader.take(){let _=h.join();}let tail=rx.try_recv().unwrap_or_default();result.map_err(|e|{let tail=String::from_utf8_lossy(&tail);if tail.trim().is_empty(){e}else{format!("{e}; process stderr: {}",tail.trim())}})
}
#[cfg(test)]mod wait_tests{use super::*;
#[test]fn file_command_failure_tail_is_bounded(){let error=wait_command(test_child::command("tail").arg("FINAL-MUX-ERROR"),Duration::from_secs(2)).unwrap_err();assert!(error.ends_with("FINAL-MUX-ERROR"));assert!(error.len()<8300);}
#[test]fn wait_timeout_reaps_real_process(){let path=std::env::temp_dir().join(format!("kimo-wait-pid-{}",std::process::id()));let error=wait_command(test_child::command("sleep").arg(&path),test_child::STALL_DEADLINE).unwrap_err();assert!(error.contains("deadline"));test_child::assert_marker_reaped(&path);}
}
