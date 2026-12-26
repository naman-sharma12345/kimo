//! A 1080p export once died silently on a 2 GB box. Keep the hard ceiling
//! below host/cgroup RAM, reserve the shared recycle pool once, and prove
//! that worker selection is maximal within the remaining admitted bytes.
use kimo_core::{effects,guard};
use std::sync::atomic::Ordering::Relaxed;
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[global_allocator] static A:guard::Counting=guard::Counting;
const MIB:usize=1<<20;
const TEST_BUDGET:usize=1200*MIB;

// The runtime reserves the pool's remaining possible growth once per export;
// the documented cap is 128 MiB or one twelfth of the configured heap.
fn pool_allowance(budget:usize)->usize{(128*MIB).min(budget/12)}
fn frame_worker_bytes(w:u32,h:u32)->usize{w as usize*h as usize*16*guard::FRAME_BUFFERS_SAFE}
fn host_limit()->usize{
    let mem=std::fs::read_to_string("/proc/meminfo").ok();
    let limits=["/sys/fs/cgroup/memory.max","/sys/fs/cgroup/memory/memory.limit_in_bytes"]
        .map(|path|std::fs::read_to_string(path).ok());
    guard::total_mem_from(mem.as_deref(),&limits)
}
struct Restore {budget:usize,hard:usize}
impl Restore{
    fn new()->Self{effects::pool_clear();Self{budget:guard::BUDGET.load(Relaxed),hard:guard::HARD.load(Relaxed)}}
}
impl Drop for Restore{
    fn drop(&mut self){effects::pool_clear();guard::BUDGET.store(self.budget,Relaxed);guard::HARD.store(self.hard,Relaxed);}
}
fn init_1200(){
    let old_mb=std::env::var_os("KIMO_MEM_MB");
    let old_bytes=std::env::var_os("KIMO_MEMORY_BUDGET_BYTES");
    std::env::set_var("KIMO_MEM_MB","1200");
    std::env::remove_var("KIMO_MEMORY_BUDGET_BYTES");
    guard::init();
    for (k,v) in [("KIMO_MEM_MB",old_mb),("KIMO_MEMORY_BUDGET_BYTES",old_bytes)]{
        if let Some(v)=v{std::env::set_var(k,v)}else{std::env::remove_var(k)}
    }
    assert_eq!(guard::BUDGET.load(Relaxed),TEST_BUDGET);
}
fn check_cold_workers(w:u32,h:u32,cpus:usize,budget:usize)->usize{
    let per=frame_worker_bytes(w,h);
    let used=guard::LIVE.load(Relaxed).saturating_add(pool_allowance(budget));
    let available=budget.saturating_sub(used);
    let n=guard::export_threads(w,h,cpus);
    assert_eq!(n,(available/per).clamp(1,cpus.max(1)),"{w}x{h}: available={available}, per={per}, workers={n}");
    if per<=available{
        assert!(n*per<=available,"worker estimate exceeds reserved budget");
        assert!(n==cpus.max(1)||(n+1)*per>available,"could safely admit another worker");
    }else{
        // export_threads is a scheduling hint, not admission: the strict
        // export_plan below must refuse when even one worker cannot fit.
        assert_eq!(n,1);
    }
    n
}
#[test] fn hard_ceiling_is_below_physical_ram_and_threads_follow_budget(){
    let _g=LOCK.lock().unwrap_or_else(|e|e.into_inner());let _restore=Restore::new();
    init_1200();let hard=guard::HARD.load(Relaxed);let total=host_limit();
    let old_hard=TEST_BUDGET+TEST_BUDGET/4+512*MIB;
    assert!(hard<=total/100*85,"hard ceiling {hard} must be <=85% of effective RAM {total}");
    assert!(hard<=old_hard,"hard ceiling must not exceed old additive limit");
    let hd=check_cold_workers(1920,1080,8,TEST_BUDGET);
    let hd720=check_cold_workers(1280,720,8,TEST_BUDGET);
    let uhd=check_cold_workers(3840,2160,8,TEST_BUDGET);
    assert_eq!(hd,2,"379.6875 MiB per 1080p worker +100 MiB shared pool: three would require >1200 MiB");
    assert_eq!(hd720,6,"168.75 MiB per 720p worker +100 MiB shared pool: seven would require >1200 MiB");
    assert!(uhd<=hd&&hd<=hd720);
    assert_eq!(check_cold_workers(1920,1080,1,TEST_BUDGET),1,"never exceed CPU cap");
    let mut previous=0;
    for mb in [600,900,1200,1500,1800]{
        let budget=mb*MIB;guard::BUDGET.store(budget,Relaxed);
        let count=check_cold_workers(1920,1080,8,budget);
        assert!(count>=previous,"increasing the budget must not reduce worker count");previous=count;
    }
}

#[test] fn shared_pool_is_counted_once_even_when_frames_are_already_resident(){
    let _g=LOCK.lock().unwrap_or_else(|e|e.into_inner());let _restore=Restore::new();
    // Select a budget just above the 3-worker threshold, with only ~4 MiB
    // spare headroom after actual unrelated live allocations. Charging an
    // 8 MiB already-recycled frame twice would wrongly reduce throughput.
    let per=frame_worker_bytes(1920,1080);
    let live=guard::LIVE.load(Relaxed);
    let budget=(3*per+live+4*MIB).saturating_mul(12).div_ceil(11);
    guard::BUDGET.store(budget,Relaxed);
    assert!(pool_allowance(budget)<128*MIB);
    assert_eq!(check_cold_workers(1920,1080,8,budget),3);
    let f=effects::Frame::new(1024,512);
    let resident=f.d.capacity()*4;assert!(resident>=8*MIB);
    effects::recycle(f.d);
    assert!(guard::LIVE.load(Relaxed)>=live+resident-64*1024,"real recycled storage must be counted");
    assert_eq!(guard::export_threads(1920,1080,8),3,"resident pool bytes must replace, not add to, its growth reservation");
    effects::pool_clear();assert_eq!(check_cold_workers(1920,1080,8,budget),3);
}

#[test] fn oversize_export_returns_an_error_and_small_budgets_scale_down(){
    let _g=LOCK.lock().unwrap_or_else(|e|e.into_inner());let _restore=Restore::new();
    init_1200();
    // Independent deterministic host profile: the runtime has charged future
    // optional pool growth in live AND host available, plus the real encoder.
    let pool=pool_allowance(TEST_BUDGET);
    let profile=guard::MemProfile{budget:TEST_BUDGET,live:pool,available:Some(TEST_BUDGET-pool)};
    assert_eq!(guard::export_plan_with(&profile,1920,1080,8,true,guard::FRAME_BUFFERS_SAFE).unwrap(),(2,true));
    for (w,h) in [(3840,2160),(7680,4320)]{
        let e=guard::export_plan_with(&profile,w,h,8,false,guard::FRAME_BUFFERS_SAFE)
            .expect_err("strict admission must refuse when even one worker plus encoder cannot fit");
        assert!(e.contains("needs about")&&e.contains("KIMO_MEM_MB"),"{e}");
    }
    // Real host can have less available memory than the deterministic box.
    match guard::export_plan(1920,1080,8,false){
        Ok((n,low))=>{
            let enc=if low{guard::ENCODER_RSS_1080P_LOW}else{guard::ENCODER_RSS_1080P};
            assert!(n>=1&&n*frame_worker_bytes(1920,1080)+enc+pool<=TEST_BUDGET);
        },
        Err(e)=>assert!(e.contains("needs about"),"{e} (host memory was low)"),
    }
    assert!(guard::export_plan(7680,4320,8,false).unwrap_err().contains("KIMO_MEM_MB"));
}
#[test] fn oversize_frame_is_an_error_not_an_abort(){
    let _g=LOCK.lock().unwrap_or_else(|e|e.into_inner());let _restore=Restore::new();
    guard::BUDGET.store(300*MIB,Relaxed);
    let e=effects::Frame::try_new(7680,4320).err().expect("8K must not fit 300 MB");
    assert!(e.contains("memory budget exceeded"),"{e}");
    let e=effects::Frame::try_new(usize::MAX/8,8).err().expect("overflow must be an error");
    assert!(e.contains("overflows"),"{e}");
    assert!(effects::Frame::try_new(320,180).is_ok());
}
