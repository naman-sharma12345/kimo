//! Optional exact joint-frame pixel waves. Reserve a proven upper bound on
//! actual BVH charges per stripe before starting any worker; no atomics on
//! each ray, speculative retry, per-thread independent budget or new pixels.
const STACK:usize=2<<20;
const WORKER_OVERHEAD:usize=64<<10;
#[derive(Clone,Copy,Debug)]
pub(super) struct Policy{pub workers:usize,pub min_pixels:usize,pub target_pixels:usize}
impl Policy{
    pub fn requested()->Option<Self>{
        if std::env::var("KIMO_NATIVE_RAY_PARALLEL").ok().as_deref()!=Some("1"){return None}
        let workers=crate::par::threads().min(std::thread::available_parallelism().map(|n|n.get()).unwrap_or(1)).max(1);
        Some(Self{workers,min_pixels:64,target_pixels:256})
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Wave{pub pixels:usize,pub chunk:usize,pub workers:usize,pub credits:u64}
pub(super) fn per_pixel(query:u64,samples:u64,beams:usize)->Option<u64>{
    query.checked_mul(samples)?.checked_mul(u64::try_from(beams).ok()?.checked_add(1)?)
}
pub(super) fn plan(pixels:usize,remaining:u64,cost:u64,policy:Policy)->Option<Wave>{
    // Zero geometry has no BVH work; keep that inexpensive path serial.
    if cost==0||policy.workers<2||policy.min_pixels==0||policy.target_pixels==0{return None}
    let possible=usize::try_from(remaining/cost).unwrap_or(usize::MAX).min(pixels);
    let n=possible.min(policy.workers.checked_mul(policy.target_pixels)?);
    let wanted=policy.workers.min(n/policy.min_pixels);
    if wanted<2{return None}
    let chunk=n.div_ceil(wanted);
    let workers=n.div_ceil(chunk);
    if workers<2{return None}
    let credits=u64::try_from(n).ok()?.checked_mul(cost)?;
    if credits>remaining{return None}
    Some(Wave{pixels:n,chunk,workers,credits})
}
pub(super) fn stack_bytes(workers:usize)->Option<usize>{workers.checked_mul(STACK.checked_add(WORKER_OVERHEAD)?)}
/// Extra estimated headroom only: the native loader can grow its rendezvous
/// raw queue while a frame composites. Two 10-bit YUV444 frames need ≤12 B/px.
/// Reserve 16 B/px conservatively in addition to explicit worker stacks.
/// This is admission margin, not a second full-frame allocation or a held
/// allocator credit; actual heap stays accounted by the existing hard guard.
pub(super) fn loader_margin(pixels:usize)->Option<usize>{pixels.checked_mul(16)}
pub(super) fn admit_stacks(workers:usize,pixels:usize)->bool{
    let Some(bytes)=stack_bytes(workers).and_then(|s|s.checked_add(loader_margin(pixels)?))else{return false};
    if crate::resource_limits::reserve(bytes).is_err(){return false}
    crate::guard::MemProfile::host().available.is_none_or(|a|a>=bytes)
}
/// No current render state or mutable geometry enters another thread. Worker
/// results returned in stable stripe order. Thread allocation failure after
/// launching another worker must fail the unpublished frame, never rerender
/// partly-mutated pixels. All started workers join before any return/unwind.
pub(super) fn run<S:Send>(
    data:&mut [f32],start:usize,wave:Wave,cost:u64,
    f:impl Fn(usize,&mut[f32],u64)->Result<(S,u64),String>+Sync,
)->Result<Vec<(S,u64)>,String>{
    debug_assert_eq!(data.len(),wave.pixels*4);
    let limits=crate::resource_limits::current();
    std::thread::scope(|scope|{
        let mut handles=Vec::with_capacity(wave.workers);
        let mut spawn_error=None;
        for (idx,chunk) in data.chunks_mut(wave.chunk*4).enumerate(){
            let at=start+idx*wave.chunk;
            // The complete wave was admitted with checked exact credits;
            // individual stripe sizes necessarily fit this product.
            let credit=((chunk.len()/4) as u64).checked_mul(cost).ok_or("internal: native composite stripe work overflow")?;
            let f=&f;
            match crate::guard::scope_spawn_with_stack(scope,STACK,move||{
                let _limits=crate::resource_limits::install(limits);
                // Dedicated scoped worker: no nested parallel kernels.
                crate::par::set_thread_cap(1);
                crate::guard::check();
                f(at,chunk,credit)
            }){
                Ok(h)=>handles.push(h),
                Err(e)=>{spawn_error=Some(format!("native composite worker spawn: {e}"));break;}
            }
        }
        let mut results=Vec::with_capacity(handles.len());
        let mut error=None;
        let mut panic=None;
        for h in handles{
            match h.join(){
                Ok(Ok(r))=>results.push(r),
                Ok(Err(e))=>{if error.is_none(){error=Some(e);}},
                Err(p)=>{if panic.is_none(){panic=Some(p);}},
            }
        }
        if let Some(p)=panic{std::panic::resume_unwind(p)}
        if let Some(e)=error.or(spawn_error){return Err(e)}
        if results.len()!=wave.workers{return Err("internal: native composite missing worker result".into())}
        Ok(results)
    })
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn scoped_workers_own_exact_slices_inherit_limits_and_fail_atomically(){
        let p=Policy{workers:4,min_pixels:1,target_pixels:4};
        let w=plan(16,160,10,p).unwrap();
        let mut data=[0f32;64];
        let mut limits=crate::resource_limits::current();limits.max_samples=123;
        let _scope=crate::resource_limits::install(limits);
        let r=run(&mut data,7,w,10,|at,chunk,credit|{
            assert_eq!(crate::resource_limits::current().max_samples,123);
            assert_eq!(crate::par::threads(),1);
            assert_eq!(credit,(chunk.len()/4) as u64*10);
            for (i,px) in chunk.chunks_exact_mut(4).enumerate(){px.fill((at+i) as f32);}
            Ok((at,chunk.len() as u64/4))
        }).unwrap();
        assert_eq!(r,[(7,4),(11,4),(15,4),(19,4)]);
        for (i,pixel) in data.chunks_exact(4).enumerate(){assert_eq!(pixel,[(7+i) as f32;4]);}
        let err=run::<()>(&mut data,0,w,10,|at,_,_|{
            if at==0 {std::thread::sleep(std::time::Duration::from_millis(5));}
            Err(format!("stripe {at}"))
        }).err().unwrap();
        assert_eq!(err,"stripe 0","first row-ordered typed error, not completion order");
    }

    #[test]
    fn scoped_worker_cancellation_token_reaches_every_band(){
        use std::sync::atomic::{AtomicUsize,Ordering::SeqCst};
        let policy=Policy{workers:4,min_pixels:1,target_pixels:4};let w=plan(16,160,10,policy).unwrap();
        let mut data=[0f32;64];
        let token=crate::guard::new_token();let ready=AtomicUsize::new(0);
        let result=crate::guard::with_token(&token,||std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{
            run::<()>(&mut data,0,w,10,|_,_,_|{
                // All workers entered the same inherited cancellation scope
                // before the first worker triggers the call token.
                assert!(crate::guard::current_token().is_some_and(|t|std::sync::Arc::ptr_eq(&t,&token)));
                let entered=ready.fetch_add(1,SeqCst)+1;
                if entered==w.workers{token.store(true,SeqCst);}
                let then=std::time::Instant::now();
                while !token.load(SeqCst){assert!(then.elapsed()<std::time::Duration::from_secs(5));std::thread::yield_now();}
                crate::guard::check();
                Ok(((),0))
            })
        })));
        assert!(result.is_err(),"cancelled wave must unwind the unpublished frame");
        assert_eq!(ready.load(SeqCst),w.workers);
    }
    #[test]
    fn wave_admission_checked_integer_budget_and_serial_tail(){
        let p=Policy{workers:8,min_pixels:4,target_pixels:13};
        let c=per_pixel(2743,4,9).unwrap();assert_eq!(c,109720);
        assert_eq!(per_pixel(u64::MAX,2,0),None);
        assert_eq!(per_pixel(u64::MAX,1,1),None);
        assert_eq!(plan(100,7*c,c,p),None);
        assert_eq!(plan(100,0,0,p),None);
        assert_eq!(loader_margin(512*288),Some(512*288*16));
        assert_eq!(loader_margin(usize::MAX),None);
        let w=plan(100,8*c,c,p).unwrap();
        assert_eq!((w.pixels,w.chunk,w.workers,w.credits),(8,4,2,8*c));
        for n in 0..121 {for budget in (0..150).map(|v|v*c+3){
            if let Some(w)=plan(n,budget,c,p){
                assert!(w.workers>=2&&w.workers<=p.workers&&w.pixels<=n);
                assert!(w.credits<=budget&&w.credits==(w.pixels as u64)*c);
                assert_eq!(w.pixels.div_ceil(w.chunk),w.workers);
            }
        }}
    }
}
