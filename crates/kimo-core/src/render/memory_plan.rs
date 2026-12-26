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
}
