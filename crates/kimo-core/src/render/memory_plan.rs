//! Arithmetic-only bounded decode and frame-composition admission.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct DecodeCost { pub heap: usize, pub child: usize }

/// Pick a contiguous decode wave in source order. Alias jobs borrow a
/// previously decoded buffer; each real decoder has estimated Rust-owned
/// heap and external decoder-process RSS. No unbounded thread-per-clip fanout.
pub(super) fn decode_wave(
    costs: &[Option<DecodeCost>], start: usize, cpus: usize,
    heap_headroom: usize, host_headroom: usize,
) -> usize {
    let (mut end, mut own, mut heap, mut child) = (start, 0, 0usize, 0usize);
    for cost in &costs[start..] {
        if let Some(cost) = cost {
            let h = heap.saturating_add(cost.heap);
            let c = child.saturating_add(cost.child);
            if own >= cpus.max(1) || h > heap_headroom || h.saturating_add(c) > host_headroom { break; }
            heap = h; child = c; own += 1;
        }
        end += 1;
    }
    end
}

/// How many frame slots and workers fit AFTER the decoded cache and any
/// older queued encoder frames occupy the live heap. Prefer more in-flight
/// workers, then more completed output slots. Zero means refuse rather
/// than force one worker to run through a failed memory admission.
pub(super) fn compose_plan(
    width: u32, height: u32, buffers: usize, bytes_per_output_pixel: usize,
    max_slots: usize, max_workers: usize, headroom: usize,
) -> (usize, usize) {
    let px = (width as usize).saturating_mul(height as usize);
    let scratch = px.saturating_mul(16).saturating_mul(buffers.max(1)).max(1);
    let output = px.saturating_mul(bytes_per_output_pixel).max(1);
    for workers in (1..=max_slots.min(max_workers)).rev() {
        let slots = (headroom.saturating_sub(scratch.saturating_mul(workers))/output).min(max_slots);
        if slots >= workers { return (slots, workers); }
    }
    (0,0)
}

/// The prefetch snapshot may retain up to one new decoded window plus
/// one independent decoder wave. If every active held frame cannot fit
/// its cache, each worker can transiently produce one canvas before the
/// aggregate limit rejects it. Count the actual decoder wave width (not
/// the possibly smaller render-worker count). Child RSS is an estimate.
pub(super) fn prefetch_bytes(window:usize,canvas:usize,child:usize,jobs:usize,decoder_cap:usize)->usize {
    let workers=jobs.min(decoder_cap.max(1));
    let wave=window.max(canvas.saturating_mul(workers));
    window.saturating_add(wave)
        .saturating_add(child.saturating_add(1<<20).saturating_mul(workers))
}

/// Existing entries already consume LIVE. Only budget possible additional
/// optional storage, and don't charge a cache that cannot insert.
pub(super) fn static_growth(cap:usize,used:usize,entries:usize,enabled:bool)->usize {
    if !enabled || entries>=512 {0} else {cap.saturating_sub(used)}
}
#[cfg(test)]
mod tests {
    use super::*;
    fn job(heap: usize, child: usize) -> Option<DecodeCost> { Some(DecodeCost { heap, child }) }
    #[test]
    fn aliases_free_but_independent_decoders_obey_cpu_and_bytes() {
        let jobs = [job(64, 40), None, job(80, 40), job(200, 40), None];
        assert_eq!(decode_wave(&jobs, 0, 1, 1000, 1000), 2);
        assert_eq!(decode_wave(&jobs, 0, 8, 150, 1000), 3);
        assert_eq!(decode_wave(&jobs, 0, 8, 1000, 200), 2);
        assert_eq!(decode_wave(&jobs, 3, 8, 199, 1000), 3);
        assert_eq!(decode_wave(&jobs, 3, 1, 200, 240), 5);
        assert_eq!(decode_wave(&jobs, 1, 1, 0, 0), 2);
    }

    #[test]
    fn output_slots_and_workers_are_both_reserved() {
        let full = 1920 * 1080 * 16;
        assert_eq!(compose_plan(1920,1080,12,4,4,4,12*full+full/4-1),(0,0));
        assert_eq!(compose_plan(1920,1080,12,4,4,4,12*full+full/4),(1,1));
        assert_eq!(compose_plan(1920,1080,12,4,4,4,25*full),(4,2));
        assert_eq!(compose_plan(1920,1080,12,8,4,4,25*full),(2,2));
        assert_eq!(compose_plan(3840,2160,12,4,4,1,usize::MAX),(4,1));
        assert_eq!(compose_plan(3840,2160,usize::MAX,4,4,1,1<<20),(0,0));
    }

    #[test]
    fn prefetch_reserves_actual_wave_even_if_render_admission_is_smaller() {
        let m=1usize<<20;
        // A 16 MiB cache plus eight held 8 MiB plates in one decode wave,
        // each with its own 64 MiB external child estimate + small pipe.
        assert_eq!(prefetch_bytes(16*m,8*m,64*m,10,8),(16+64+8*65)*m);
        assert_eq!(prefetch_bytes(16*m,8*m,64*m,10,2),(16+16+2*65)*m);
        assert_eq!(prefetch_bytes(64*m,2*m,64*m,1,8),(64+64+65)*m);
    }
    #[test]
    fn future_static_storage_does_not_double_count_live_crops() {
        assert_eq!(static_growth(128,64,2,true),64);
        assert_eq!(static_growth(128,128,2,true),0);
        assert_eq!(static_growth(128,160,2,true),0);
        assert_eq!(static_growth(128,0,512,true),0);
        assert_eq!(static_growth(128,0,0,false),0);
    }
}
