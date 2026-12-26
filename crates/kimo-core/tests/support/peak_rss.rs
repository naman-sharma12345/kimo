//! Real process peak resident/working-set memory in KiB, not a current-RSS
//! sample or an artificial zero on Windows.
#[cfg(target_os = "linux")]
pub fn peak_rss_kib() -> Result<u64, String> {
    let status = std::fs::read_to_string("/proc/self/status").map_err(|e| e.to_string())?;
    let mut fields = status
        .lines()
        .find(|l| l.starts_with("VmHWM:"))
        .ok_or("missing Linux VmHWM")?
        .split_whitespace();
    let value: u64 = fields
        .nth(1)
        .ok_or("missing peak RSS value")?
        .parse::<u64>()
        .map_err(|e| e.to_string())?;
    if fields.next() != Some("kB") || value == 0 {
        return Err("invalid Linux VmHWM units/value".into());
    }
    Ok(value)
}

#[cfg(target_os = "windows")]
pub fn peak_rss_kib() -> Result<u64, String> {
    // PROCESS_MEMORY_COUNTERS from psapi.h. DWORDs are u32 and SIZE_T is usize
    // on both Windows x86 and x64. The Win7+ K32 API avoids a new Rust dependency.
    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_nonpaged_pool_usage: usize,
        quota_nonpaged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut std::ffi::c_void,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }
    let n = std::mem::size_of::<ProcessMemoryCounters>() as u32;
    // SAFETY: the C ABI struct contains integer fields only; all-zero is valid.
    // The API writes the caller-owned struct synchronously, and the process
    // pseudo-handle returned by GetCurrentProcess does not require CloseHandle.
    let mut counters: ProcessMemoryCounters = unsafe { std::mem::zeroed() };
    counters.cb = n;
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, n) };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    if counters.peak_working_set_size == 0 {
        return Err("invalid Windows peak working-set size".into());
    }
    Ok((counters.peak_working_set_size as u64).div_ceil(1024))
}
